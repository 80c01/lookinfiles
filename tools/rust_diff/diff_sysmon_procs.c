/* Differential test of sysmon_procs (tools/rust_difftest.sh
 * src/sysmon/sysmon_procs.c), on the frame of gtk_side.h.
 *
 * Each round: a process list in a tall window (every row on screen), its
 * page size set or not (0 refused). Random steps: a reading (processes kept
 * by PID with new values, new ones, gone ones, a PID listed twice, a name
 * or a user changed, NULL names; CPU, memory, threads and states drawn
 * among few values so that ties and moves happen), an empty reading, NULL;
 * a filter (words of names and users, PIDs, conditions cpu>N, mem>NM,
 * threads>=N, nonsense, blank, NULL); a row selected or none; the sort
 * changed (a column, ascending or descending); the page size; calls with
 * NULL. Compared after each step: the rows shown (every cell's text, in
 * order), the selection, the sort, the counts (shown, total) and
 * filtered(), every message logged.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "sysmon/sysmon_procs.h"
#include "gtk_side.h"

GtkWidget* c_sysmon_procs_new(AppData* app);
GtkWidget* c_sysmon_procs_view(GtkWidget* procs);
void c_sysmon_procs_set_page_size(GtkWidget* procs, guint64 page_size);
void c_sysmon_procs_update(GtkWidget* procs, GPtrArray* list);
void c_sysmon_procs_set_filter(GtkWidget* procs, const gchar* text);
gboolean c_sysmon_procs_filtered(GtkWidget* procs);
void c_sysmon_procs_counts(GtkWidget* procs, guint* shown, guint* total);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

#define MAX_PIDS 40

static const gchar* const NAMES[] = {"bash", "Bash", "systemd", "kworker/0:1", "firefox", "café", "zsh",
                                     "python3", "a", "Xorg", "élan", ""};
static const gchar* const USERS[] = {"root", "alice", "bob", "Alice", "daemon", ""};
static const gchar STATES[] = {'R', 'S', 'D', 'Z', 'T', 't', 'I', 'X'};
static const gchar* const FILTERS[] = {"bash", "BASH", "root", "ali", "1", "12", "cpu>10", "cpu>=50", "mem>100M",
                                       "mem<1G", "threads>=4", "bash cpu>5", "root threads<3", "zzz", "  ", "",
                                       "cpu>", "é", "o s", "mem>0"};

typedef struct {
    gboolean alive;
    gchar* name;
    gchar* user;
    gdouble cpu;
    guint64 rss_pages;
    guint threads;
    gchar state;
} Model;

typedef struct {
    GtkWidget* win;
    GtkWidget* procs;
    AppData* app;
    Model m[MAX_PIDS];
} World;

static void model_new(Model* m) {
    g_free(m->name);
    g_free(m->user);
    m->alive = TRUE;
    m->name = gtk_side_pick(10) == 0 ? NULL : g_strdup(GTK_SIDE_SOME(NAMES));
    m->user = gtk_side_pick(10) == 0 ? NULL : g_strdup(GTK_SIDE_SOME(USERS));
    m->cpu = (gdouble)gtk_side_pick(4) * 12.5 + (gtk_side_pick(3) == 0 ? 0.05 : 0.0);
    m->rss_pages = (guint64)gtk_side_pick(5) * 25000;
    m->threads = (guint)gtk_side_pick(6);
    m->state = STATES[gtk_side_pick(G_N_ELEMENTS(STATES))];
}

/* New values for some processes, some gone, some new */
static void reading(World* w, GPtrArray* list, GString* s) {
    for (gint pid = 0; pid < MAX_PIDS; pid++) {
        Model* m = &w->m[pid];
        gint what = gtk_side_pick(10);
        if (!m->alive) {
            if (what < 2) model_new(m);
        } else if (what == 0) {
            m->alive = FALSE;
        } else if (what < 4) {
            m->cpu = (gdouble)gtk_side_pick(4) * 12.5;
            m->rss_pages = (guint64)gtk_side_pick(5) * 25000;
            m->threads = (guint)gtk_side_pick(6);
            m->state = STATES[gtk_side_pick(G_N_ELEMENTS(STATES))];
        } else if (what == 4) {
            g_free(m->name);
            m->name = g_strdup(GTK_SIDE_SOME(NAMES));
        } else if (what == 5) {
            g_free(m->user);
            m->user = g_strdup(GTK_SIDE_SOME(USERS));
        }
        if (!m->alive) continue;
        gint copies = gtk_side_pick(15) == 0 ? 2 : 1; /* listed twice */
        for (gint c = 0; c < copies; c++) {
            SysProc* p = g_new0(SysProc, 1);
            p->pid = pid * 7 + 1;
            p->name = g_strdup(m->name);
            p->user = g_strdup(m->user);
            p->cpu_percent = m->cpu;
            p->rss_pages = m->rss_pages;
            p->threads = m->threads;
            p->state = m->state;
            g_ptr_array_insert(list, (gint)gtk_side_pick((gint)list->len + 1), p);
        }
    }
    g_string_append_printf(s, "reading of %u", list->len);
}

static void free_proc(gpointer data) {
    SysProc* p = data;
    g_free(p->name);
    g_free(p->user);
    g_free(p);
}

/* The rows on screen: every cell's text, in order */
static void rows_text(GtkWidget* w, GString* s) {
    const gchar* type = G_OBJECT_TYPE_NAME(w);
    if (g_strcmp0(type, "GtkColumnViewRowWidget") == 0 && gtk_widget_get_child_visible(w) &&
        gtk_widget_get_visible(w)) {
        GString* row = g_string_new(NULL);
        for (GtkWidget* cell = gtk_widget_get_first_child(w); cell != NULL; cell = gtk_widget_get_next_sibling(cell)) {
            GtkWidget* label = gtk_widget_get_first_child(cell);
            while (label != NULL && !GTK_IS_LABEL(label)) label = gtk_widget_get_first_child(label);
            if (label == NULL) continue;
            g_string_append_printf(row, "%s|", gtk_label_get_text(GTK_LABEL(label)));
        }
        if (row->len > 0) {
            g_string_append_printf(s, "  %s%s\n", gtk_widget_has_css_class(w, "selected") ? "* " : "", row->str);
        }
        g_string_free(row, TRUE);
        return;
    }
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) rows_text(c, s);
}

static gchar* state_of(gpointer data) {
    World* w = data;
    GString* s = g_string_new(NULL);
    GtkWidget* view = CALL(sysmon_procs_view)(w->procs);
    guint shown = 0, total = 0;
    CALL(sysmon_procs_counts)(w->procs, &shown, &total);
    g_string_append_printf(s, "shown %u total %u filtered %d\n", shown, total, CALL(sysmon_procs_filtered)(w->procs));
    GtkSelectionModel* model = gtk_column_view_get_model(GTK_COLUMN_VIEW(view));
    g_string_append_printf(s, "selected %u\n", gtk_single_selection_get_selected(GTK_SINGLE_SELECTION(model)));
    GtkColumnViewSorter* sorter = GTK_COLUMN_VIEW_SORTER(gtk_column_view_get_sorter(GTK_COLUMN_VIEW(view)));
    GtkColumnViewColumn* col = gtk_column_view_sorter_get_primary_sort_column(sorter);
    g_string_append_printf(s, "sort %s %d\n", col != NULL ? gtk_column_view_column_get_title(col) : "(none)",
                           gtk_column_view_sorter_get_primary_sort_order(sorter));
    GListModel* columns = gtk_column_view_get_columns(GTK_COLUMN_VIEW(view));
    g_string_append_printf(s, "columns %u\n", g_list_model_get_n_items(columns));
    rows_text(view, s);
    return g_string_free(s, FALSE);
}

static void run(guint rounds) {
    for (guint round = 0; round < rounds; round++) {
        World w = {0};
        w.app = g_new0(AppData, 1);
        w.win = gtk_window_new();
        gtk_window_set_default_size(GTK_WINDOW(w.win), 900, 1400);
        w.app->window = GTK_WINDOW(w.win);
        w.procs = CALL(sysmon_procs_new)(w.app);
        gtk_window_set_child(GTK_WINDOW(w.win), w.procs);
        gtk_window_present(GTK_WINDOW(w.win));
        GString* s = g_string_new(NULL);
        if (gtk_side_pick(3) == 0) {
            guint64 size = gtk_side_pick(3) == 0 ? 0 : (guint64)(1024 << gtk_side_pick(4));
            g_string_append_printf(s, "page size %" G_GUINT64_FORMAT "\n", size);
            CALL(sysmon_procs_set_page_size)(w.procs, size);
        }
        gtk_side_set_state(state_of, &w);
        gtk_side_settle(w.win);
        gchar* st = state_of(&w);
        g_string_append(s, st);
        g_free(st);
        gchar* label = g_strdup_printf("round %u build", round);
        gtk_side_record(label, s->str);
        g_free(label);
        gint steps = 4 + gtk_side_pick(12);
        for (gint i = 0; i < steps; i++) {
            g_string_truncate(s, 0);
            gint what = gtk_side_pick(10);
            GtkWidget* view = CALL(sysmon_procs_view)(w.procs);
            switch (what) {
            case 0:
            case 1:
            case 2:
            case 3: { /* a reading */
                GPtrArray* list = g_ptr_array_new_with_free_func(free_proc);
                if (gtk_side_pick(15) != 0) reading(&w, list, s);
                else g_string_append(s, "empty reading");
                CALL(sysmon_procs_update)(w.procs, list);
                g_ptr_array_unref(list);
                CALL(sysmon_procs_update)(w.procs, NULL);
                break;
            }
            case 4:
            case 5: { /* a filter */
                const gchar* f = gtk_side_pick(12) == 0 ? NULL : GTK_SIDE_SOME(FILTERS);
                g_string_append_printf(s, "filter '%s'", f != NULL ? f : "(null)");
                CALL(sysmon_procs_set_filter)(w.procs, f);
                break;
            }
            case 6: { /* a row selected */
                GtkSelectionModel* model = gtk_column_view_get_model(GTK_COLUMN_VIEW(view));
                guint n = g_list_model_get_n_items(G_LIST_MODEL(model));
                guint pos = gtk_side_pick(4) == 0 || n == 0 ? GTK_INVALID_LIST_POSITION : (guint)gtk_side_pick((gint)n);
                g_string_append_printf(s, "select %u", pos);
                gtk_single_selection_set_selected(GTK_SINGLE_SELECTION(model), pos);
                break;
            }
            case 7: { /* the sort */
                GListModel* columns = gtk_column_view_get_columns(GTK_COLUMN_VIEW(view));
                guint n = g_list_model_get_n_items(columns);
                GtkColumnViewColumn* col = g_list_model_get_item(columns, (guint)gtk_side_pick((gint)n));
                GtkSortType order = gtk_side_pick(2) ? GTK_SORT_ASCENDING : GTK_SORT_DESCENDING;
                g_string_append_printf(s, "sort %s %d", gtk_column_view_column_get_title(col), order);
                gtk_column_view_sort_by_column(GTK_COLUMN_VIEW(view), col, order);
                g_object_unref(col);
                break;
            }
            case 8: { /* the page size */
                guint64 size = gtk_side_pick(3) == 0 ? 0 : (guint64)(1024 << gtk_side_pick(4));
                g_string_append_printf(s, "page size %" G_GUINT64_FORMAT, size);
                CALL(sysmon_procs_set_page_size)(w.procs, size);
                break;
            }
            default: { /* NULL */
                g_string_append(s, "NULL calls");
                guint a = 7, b = 7;
                CALL(sysmon_procs_counts)(NULL, &a, &b);
                CALL(sysmon_procs_counts)(w.procs, NULL, NULL);
                g_string_append_printf(s, " %u %u %p %d", a, b, (void*)CALL(sysmon_procs_view)(NULL),
                                       CALL(sysmon_procs_filtered)(NULL));
                CALL(sysmon_procs_set_filter)(NULL, "x");
                CALL(sysmon_procs_update)(NULL, NULL);
                CALL(sysmon_procs_set_page_size)(NULL, 4096);
                break;
            }
            }
            gtk_side_settle(w.win);
            g_string_append_c(s, '\n');
            st = state_of(&w);
            g_string_append(s, st);
            g_free(st);
            label = g_strdup_printf("round %u step %d (%d)", round, i, what);
            gtk_side_record(label, s->str);
            g_free(label);
        }
        g_string_free(s, TRUE);
        gtk_side_set_state(NULL, NULL);
        gtk_window_destroy(GTK_WINDOW(w.win));
        gtk_side_wait(NULL, 50);
        for (gint pid = 0; pid < MAX_PIDS; pid++) {
            g_free(w.m[pid].name);
            g_free(w.m[pid].user);
        }
        /* w.app kept: focus_route may still hold it */
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "sysmon_procs", run);
}
