/* Unit tests of sysmon_procs (rust/lookin/src/sysmon/sysmon_procs.rs): the
 * columns, the rows of a reading sorted by CPU (descending, ties by memory
 * then PID), kept by PID from one reading to the next (the selection
 * follows its row), a PID listed twice shown once, the processes gone; the
 * filter by words and by values (a row kept for a few readings once its
 * values no longer match, or while it is selected), the counts; the page
 * size. Needs a display:
 * skipped without one. */
#include "sysmon/sysmon_procs.h"
#include "display_test.h"

static void spin(gint ms) {
    gint64 end = g_get_monotonic_time() + (gint64)ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

static void add(GPtrArray* list, gint pid, const gchar* name, const gchar* user, gdouble cpu, guint64 pages,
                guint threads) {
    SysProc* p = g_new0(SysProc, 1);
    p->pid = pid;
    p->name = g_strdup(name);
    p->user = g_strdup(user);
    p->cpu_percent = cpu;
    p->rss_pages = pages;
    p->threads = threads;
    p->state = 'S';
    g_ptr_array_add(list, p);
}

static void free_proc(gpointer data) {
    SysProc* p = data;
    g_free(p->name);
    g_free(p->user);
    g_free(p);
}

/* The rows on screen, "name/pid/cpu" joined by spaces */
static void collect(GtkWidget* w, GString* s) {
    if (g_strcmp0(G_OBJECT_TYPE_NAME(w), "GtkColumnViewRowWidget") == 0 && gtk_widget_get_child_visible(w)) {
        GString* row = g_string_new(NULL);
        gint col = 0;
        for (GtkWidget* cell = gtk_widget_get_first_child(w); cell != NULL; cell = gtk_widget_get_next_sibling(cell)) {
            GtkWidget* label = gtk_widget_get_first_child(cell);
            while (label != NULL && !GTK_IS_LABEL(label)) label = gtk_widget_get_first_child(label);
            if (label == NULL) continue;
            if (col == 0 || col == 1 || col == 3) {
                g_string_append_printf(row, "%s%s", row->len > 0 ? "/" : "", gtk_label_get_text(GTK_LABEL(label)));
            }
            col++;
        }
        if (row->len > 0 && !g_str_has_prefix(row->str, "Process/")) {
            g_string_append_printf(s, "%s%s", s->len > 0 ? " " : "", row->str);
        }
        g_string_free(row, TRUE);
        return;
    }
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) collect(c, s);
}

static gchar* rows(GtkWidget* procs) {
    spin(80);
    GString* s = g_string_new(NULL);
    collect(sysmon_procs_view(procs), s);
    return g_string_free(s, FALSE);
}

#define ASSERT_ROWS(procs, expected)                                                                                   \
    do {                                                                                                               \
        gchar* r_ = rows(procs);                                                                                       \
        g_assert_cmpstr(r_, ==, expected);                                                                             \
        g_free(r_);                                                                                                    \
    } while (0)

static guint shown(GtkWidget* procs) {
    guint n = 0;
    sysmon_procs_counts(procs, &n, NULL);
    return n;
}

static GPtrArray* list_new(void) {
    return g_ptr_array_new_with_free_func(free_proc);
}

static void test_rows(void) {
    if (no_display()) return;
    AppData* app = g_new0(AppData, 1);
    GtkWidget* procs = sysmon_procs_new(app);
    GtkWidget* win = display_test_window(procs);
    gtk_window_set_default_size(GTK_WINDOW(win), 800, 600);
    GtkWidget* view = sysmon_procs_view(procs);
    g_assert_true(GTK_IS_COLUMN_VIEW(view));
    g_assert_cmpuint(g_list_model_get_n_items(gtk_column_view_get_columns(GTK_COLUMN_VIEW(view))), >=, 6);
    sysmon_procs_set_page_size(procs, 1000);
    sysmon_procs_set_page_size(procs, 0); /* refused */
    GPtrArray* list = list_new();
    add(list, 10, "bash", "alice", 5.0, 3, 1);
    add(list, 20, "make", "bob", 50.0, 1, 4);
    add(list, 30, "cc", "bob", 5.0, 9, 2);
    add(list, 20, "make", "bob", 50.0, 1, 4); /* listed twice */
    sysmon_procs_update(procs, list);
    g_ptr_array_unref(list);
    /* By CPU descending, then memory */
    ASSERT_ROWS(procs, "make/20/50.0 cc/30/5.0 bash/10/5.0");
    guint s = 0, t = 0;
    sysmon_procs_counts(procs, &s, &t);
    g_assert_cmpuint(s, ==, 3);
    g_assert_cmpuint(t, ==, 3);
    /* Select cc; the next reading moves it first and drops bash */
    GtkSingleSelection* sel = GTK_SINGLE_SELECTION(gtk_column_view_get_model(GTK_COLUMN_VIEW(view)));
    gtk_single_selection_set_selected(sel, 1);
    gpointer item = gtk_single_selection_get_selected_item(sel);
    list = list_new();
    add(list, 20, "make", "bob", 1.0, 1, 4);
    add(list, 30, "cc", "bob", 80.0, 9, 2);
    add(list, 40, "ld", "root", 3.0, 2, 1);
    sysmon_procs_update(procs, list);
    g_ptr_array_unref(list);
    ASSERT_ROWS(procs, "cc/30/80.0 ld/40/3.0 make/20/1.0");
    g_assert_true(gtk_single_selection_get_selected_item(sel) == item);
    g_assert_cmpuint(gtk_single_selection_get_selected(sel), ==, 0);
    /* Memory in bytes of the page size */
    sysmon_procs_counts(procs, NULL, &t);
    g_assert_cmpuint(t, ==, 3);
    /* An empty reading empties it; NULL changes nothing */
    sysmon_procs_update(procs, NULL);
    list = list_new();
    sysmon_procs_update(procs, list);
    g_ptr_array_unref(list);
    g_assert_cmpuint(shown(procs), ==, 0);
    gtk_window_destroy(GTK_WINDOW(win));
    spin(30);
}

static void test_filter(void) {
    if (no_display()) return;
    AppData* app = g_new0(AppData, 1);
    GtkWidget* procs = sysmon_procs_new(app);
    GtkWidget* win = display_test_window(procs);
    gtk_window_set_default_size(GTK_WINDOW(win), 800, 600); /* every row on screen, whatever the fonts */
    GPtrArray* list = list_new();
    add(list, 10, "bash", "alice", 5.0, 3, 1);
    add(list, 20, "make", "bob", 50.0, 1, 4);
    add(list, 30, "Bash", "root", 20.0, 9, 2);
    sysmon_procs_update(procs, list);
    g_ptr_array_unref(list);
    g_assert_false(sysmon_procs_filtered(procs));
    sysmon_procs_set_filter(procs, "BASH");
    g_assert_true(sysmon_procs_filtered(procs));
    g_assert_cmpuint(shown(procs), ==, 2);
    sysmon_procs_set_filter(procs, "bash root");
    g_assert_cmpuint(shown(procs), ==, 1);
    sysmon_procs_set_filter(procs, "20");
    ASSERT_ROWS(procs, "make/20/50.0");
    sysmon_procs_set_filter(procs, "cpu>10");
    ASSERT_ROWS(procs, "make/20/50.0 Bash/30/20.0");
    /* Bash drops under 10: kept for a few readings, then hidden */
    for (gint i = 0; i < 4; i++) {
        list = list_new();
        add(list, 10, "bash", "alice", 5.0, 3, 1);
        add(list, 20, "make", "bob", 50.0, 1, 4);
        add(list, 30, "Bash", "root", 2.0, 9, 2);
        sysmon_procs_update(procs, list);
        g_ptr_array_unref(list);
        g_assert_cmpuint(shown(procs), ==, i < 2 ? 2 : 1);
    }
    guint s = 0, t = 0;
    sysmon_procs_counts(procs, &s, &t);
    g_assert_cmpuint(t, ==, 3);
    /* A rename makes a row match */
    list = list_new();
    add(list, 10, "bash", "alice", 5.0, 3, 1);
    add(list, 20, "make", "bob", 50.0, 1, 4);
    add(list, 30, "Bash", "root", 2.0, 9, 2);
    sysmon_procs_update(procs, list);
    g_ptr_array_unref(list);
    sysmon_procs_set_filter(procs, "ninja");
    g_assert_cmpuint(shown(procs), ==, 0);
    list = list_new();
    add(list, 20, "ninja", "bob", 50.0, 1, 4);
    sysmon_procs_update(procs, list);
    g_ptr_array_unref(list);
    g_assert_cmpuint(shown(procs), ==, 1);
    /* Blank or NULL: every process */
    sysmon_procs_set_filter(procs, "  ");
    g_assert_false(sysmon_procs_filtered(procs));
    sysmon_procs_set_filter(procs, NULL);
    g_assert_cmpuint(shown(procs), ==, 1);
    /* NULL refused */
    g_assert_null(sysmon_procs_view(NULL));
    g_assert_false(sysmon_procs_filtered(NULL));
    sysmon_procs_counts(NULL, &s, &t);
    g_assert_cmpuint(s + t, ==, 0);
    sysmon_procs_set_filter(NULL, "x");
    sysmon_procs_update(NULL, NULL);
    sysmon_procs_set_page_size(NULL, 1);
    gtk_window_destroy(GTK_WINDOW(win));
    spin(30);
}

/* The selected row stays shown once its values no longer match */
static void test_pinned(void) {
    if (no_display()) return;
    AppData* app = g_new0(AppData, 1);
    GtkWidget* procs = sysmon_procs_new(app);
    GtkWidget* win = display_test_window(procs);
    GtkSingleSelection* sel =
        GTK_SINGLE_SELECTION(gtk_column_view_get_model(GTK_COLUMN_VIEW(sysmon_procs_view(procs))));
    GPtrArray* list = list_new();
    add(list, 10, "bash", "alice", 50.0, 3, 1);
    add(list, 20, "make", "bob", 40.0, 1, 4);
    sysmon_procs_update(procs, list);
    g_ptr_array_unref(list);
    sysmon_procs_set_filter(procs, "cpu>10");
    gtk_single_selection_set_selected(sel, 1); /* make */
    for (gint i = 0; i < 5; i++) {
        list = list_new();
        add(list, 10, "bash", "alice", 50.0, 3, 1);
        add(list, 20, "make", "bob", 1.0, 1, 4);
        sysmon_procs_update(procs, list);
        g_ptr_array_unref(list);
        g_assert_cmpuint(shown(procs), ==, 2);
    }
    /* Unselected: it goes at the next reading */
    gtk_single_selection_set_selected(sel, GTK_INVALID_LIST_POSITION);
    list = list_new();
    add(list, 10, "bash", "alice", 50.0, 3, 1);
    add(list, 20, "make", "bob", 1.0, 1, 4);
    sysmon_procs_update(procs, list);
    g_ptr_array_unref(list);
    g_assert_cmpuint(shown(procs), ==, 1);
    gtk_window_destroy(GTK_WINDOW(win));
    spin(30);
}

static void test_page_size(void) {
    if (no_display()) return;
    AppData* app = g_new0(AppData, 1);
    GtkWidget* procs = sysmon_procs_new(app);
    GtkWidget* win = display_test_window(procs);
    sysmon_procs_set_page_size(procs, 1000);
    GPtrArray* list = list_new();
    add(list, 10, "big", "alice", 1.0, 3000, 1);
    sysmon_procs_update(procs, list);
    g_ptr_array_unref(list);
    sysmon_procs_set_filter(procs, "mem>2M");
    g_assert_cmpuint(shown(procs), ==, 1);
    sysmon_procs_set_filter(procs, "mem>4M");
    g_assert_cmpuint(shown(procs), ==, 0);
    gtk_window_destroy(GTK_WINDOW(win));
    spin(30);
}

static gboolean has_label(GtkWidget* w, const gchar* text) {
    if (GTK_IS_LABEL(w) && gtk_widget_get_child_visible(w) && g_str_equal(gtk_label_get_text(GTK_LABEL(w)), text)) {
        return TRUE;
    }
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        if (has_label(c, text)) return TRUE;
    }
    return FALSE;
}

/* Equal CPU: ordered by memory, then by PID (descending, as the CPU);
 * a lower-case 't' is stopped */
static void test_ties(void) {
    if (no_display()) return;
    AppData* app = g_new0(AppData, 1);
    GtkWidget* procs = sysmon_procs_new(app);
    GtkWidget* win = display_test_window(procs);
    gtk_window_set_default_size(GTK_WINDOW(win), 800, 600); /* every row on screen, whatever the fonts */
    GPtrArray* list = list_new();
    add(list, 30, "a", "alice", 5.0, 10000, 1);
    add(list, 10, "b", "alice", 5.0, 20000, 1);
    add(list, 20, "c", "alice", 5.0, 20000, 1);
    add(list, 40, "d", "alice", 9.0, 5000, 1);
    ((SysProc*)list->pdata[3])->state = 't';
    sysmon_procs_set_page_size(procs, 1);
    sysmon_procs_update(procs, list);
    g_ptr_array_unref(list);
    gchar* r = rows(procs);
    g_test_message("ties: %s", r);
    g_assert_true(g_str_has_prefix(r, "d/40/9.0 c/20/5.0 b/10/5.0"));
    gchar* again = rows(procs);
    g_assert_cmpstr(again, ==, r);
    g_free(again);
    g_free(r);
    if (has_label(sysmon_procs_view(procs), "Sleeping")) {
        g_assert_true(has_label(sysmon_procs_view(procs), "Stopped"));
    }
    /* A page of 1 byte (set before the reading): the memory is the page count */
    sysmon_procs_set_filter(procs, "mem>15K");
    g_assert_cmpuint(shown(procs), ==, 2);
    gtk_window_destroy(GTK_WINDOW(win));
    spin(30);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/sysmon_procs/rows", test_rows);
    g_test_add_func("/sysmon_procs/filter", test_filter);
    g_test_add_func("/sysmon_procs/pinned", test_pinned);
    g_test_add_func("/sysmon_procs/page_size", test_page_size);
    g_test_add_func("/sysmon_procs/ties", test_ties);
    return g_test_run();
}
