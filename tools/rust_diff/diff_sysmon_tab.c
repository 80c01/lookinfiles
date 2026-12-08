/* Differential test of sysmon_tab (tools/rust_difftest.sh
 * src/sysmon/sysmon_tab.c), on the frame of gtk_side.h.
 *
 * The statistics are this machine's, read by each side at its own time
 * (every second): in the texts compared a run of digits is one '#' (and a
 * size with its unit '#U'), the
 * process rows are not compared (each side lists itself), and the page is
 * compared only once a reading has surely come (a wait of 2.5 s after the
 * tab opened; before, only the notebook). Each round: an AppData with a
 * notebook holding a Preview page and, at times, pages standing for the
 * help, the search and the references (the tab goes after them), a viewer
 * box shown or hidden, three workspaces. Random steps: sysmon_tab_show(),
 * sysmon_tab_close_shown(), the close button, a middle click on the tab, the
 * notebook's page, the viewer box hidden, a wait, a filter typed in the
 * search entry, the workspace hidden, shown and removed (the current one or
 * another), calls with NULL. Compared after each step: the notebook (pages,
 * their tab labels, the current one), app->sysmon_page, is_open, each
 * workspace's page kept, the viewer box shown; once read, the page's tree
 * without the process rows; every message logged.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "sysmon/sysmon_tab.h"
#include "gtk_side.h"

void c_sysmon_tab_show(AppData* app);
gboolean c_sysmon_tab_is_open(AppData* app);
gboolean c_sysmon_tab_close_shown(AppData* app);
void c_sysmon_tab_workspace_hidden(AppData* app, VirtualLayout* ws);
void c_sysmon_tab_workspace_shown(AppData* app, VirtualLayout* ws);
void c_sysmon_tab_workspace_removed(AppData* app, VirtualLayout* ws);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

typedef struct {
    GtkWidget* win;
    AppData* app;
    gint64 opened_at; /* monotonic time the tab last opened, 0: closed */
} World;

/* The texts (label[...], tip[...], text[...]): a run of digits made one '#' */
static gchar* clean_texts(const gchar* text) {
    GString* out = g_string_new(NULL);
    gint depth = 0;
    for (const gchar* p = text; *p; p++) {
        if (*p == '[') depth++;
        else if (*p == ']' && depth > 0) depth--;
        if (depth > 0 && g_ascii_isdigit(*p)) {
            if (out->len == 0 || out->str[out->len - 1] != '#') g_string_append_c(out, '#');
            continue;
        }
        g_string_append_c(out, *p);
    }
    /* A size or a rate: its unit moves with the value (bytes, kB, MB...) */
    static GRegex* size = NULL;
    if (size == NULL) size = g_regex_new("#(?:\\.#)?[^,;\\]\\[#]{0,3}?(?:bytes?|[kMGTP]B)", G_REGEX_OPTIMIZE, 0, NULL);
    gchar* text_out = g_regex_replace_literal(size, out->str, -1, 0, "#U", 0, NULL);
    g_string_free(out, TRUE);
    return text_out;
}

/* The dump without the subtree of the column view (the process rows) */
static gchar* without_rows(const gchar* dump) {
    GString* out = g_string_new(NULL);
    gchar** lines = g_strsplit(dump, "\n", -1);
    gint skip = -1;
    for (gchar** l = lines; *l != NULL; l++) {
        gint indent = 0;
        while ((*l)[indent] == ' ') indent++;
        if (skip >= 0 && indent > skip) continue;
        skip = -1;
        if (g_str_has_prefix(*l + indent, "GtkColumnView ")) skip = indent;
        g_string_append_printf(out, "%s\n", *l);
    }
    g_strfreev(lines);
    return g_string_free(out, FALSE);
}

static void tab_text(GtkNotebook* nb, gint i, GString* s) {
    GtkWidget* page = gtk_notebook_get_nth_page(nb, i);
    GtkWidget* label = gtk_notebook_get_tab_label(nb, page);
    gchar* dump = label != NULL ? widget_dump(label) : g_strdup("(none)\n");
    gchar* first = g_strndup(dump, strcspn(dump, "\n"));
    g_string_append_printf(s, "  page %d: %s\n", i, first);
    g_free(first);
    g_free(dump);
}

static gchar* state_of(gpointer data) {
    World* w = data;
    AppData* app = w->app;
    GString* s = g_string_new(NULL);
    GtkNotebook* nb = GTK_NOTEBOOK(app->notebook);
    gint n = gtk_notebook_get_n_pages(nb);
    g_string_append_printf(s, "pages %d current %d open %d sysmon %d viewer %d\n", n, gtk_notebook_get_current_page(nb),
                           CALL(sysmon_tab_is_open)(app),
                           app->sysmon_page != NULL ? gtk_notebook_page_num(nb, app->sysmon_page) : -2,
                           gtk_widget_get_visible(app->viewer_box));
    for (gint i = 0; i < n; i++) tab_text(nb, i, s);
    for (gint i = 0; i < 3; i++) {
        g_string_append_printf(s, "ws %d page %d\n", i, app->workspaces[i].sysmon_page != NULL);
    }
    gboolean read = w->opened_at != 0 && g_get_monotonic_time() - w->opened_at > 2500000;
    if (app->sysmon_page != NULL && read) {
        gchar* dump = widget_dump(app->sysmon_page);
        gchar* rows = without_rows(dump);
        gchar* clean = clean_texts(rows);
        g_string_append(s, clean);
        g_free(clean);
        g_free(rows);
        g_free(dump);
    }
    return g_string_free(s, FALSE);
}

static GtkWidget* find_type(GtkWidget* root, GType type) {
    if (G_TYPE_CHECK_INSTANCE_TYPE(root, type)) return root;
    for (GtkWidget* c = gtk_widget_get_first_child(root); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* found = find_type(c, type);
        if (found != NULL) return found;
    }
    return NULL;
}

static GtkWidget* close_button(GtkWidget* page) {
    GtkWidget* header = gtk_widget_get_first_child(page);
    return header != NULL ? gtk_widget_get_last_child(header) : NULL;
}

static void middle_click(GtkWidget* label) {
    GListModel* list = gtk_widget_observe_controllers(label);
    for (guint i = 0; i < g_list_model_get_n_items(list); i++) {
        GtkEventController* c = g_list_model_get_item(list, i);
        if (GTK_IS_GESTURE_CLICK(c) && gtk_gesture_single_get_button(GTK_GESTURE_SINGLE(c)) == GDK_BUTTON_MIDDLE) {
            g_signal_emit_by_name(c, "released", 1, 2.0, 2.0);
        }
        g_object_unref(c);
    }
    g_object_unref(list);
}

static const gchar* const FILTERS[] = {"lookin", "root", "cpu>50", "zzzz", "", "1", "mem>1M"};

static void run(guint rounds) {
    for (guint round = 0; round < rounds; round++) {
        World w = {0};
        AppData* app = w.app = g_new0(AppData, 1);
        w.win = gtk_window_new();
        gtk_window_set_default_size(GTK_WINDOW(w.win), 1100, 800);
        app->window = GTK_WINDOW(w.win);
        GtkWidget* box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
        app->viewer_box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
        gtk_widget_set_vexpand(app->viewer_box, TRUE);
        app->notebook = gtk_notebook_new();
        gtk_widget_set_vexpand(app->notebook, TRUE);
        gtk_box_append(GTK_BOX(app->viewer_box), app->notebook);
        gtk_box_append(GTK_BOX(box), app->viewer_box);
        GtkNotebook* nb = GTK_NOTEBOOK(app->notebook);
        gtk_notebook_append_page(nb, gtk_label_new("preview"), gtk_label_new("Preview"));
        if (gtk_side_pick(2)) {
            app->help_page = gtk_label_new("help");
            gtk_notebook_append_page(nb, app->help_page, gtk_label_new("Help"));
        }
        if (gtk_side_pick(2)) {
            app->search_page = gtk_label_new("search");
            gtk_notebook_insert_page(nb, app->search_page, gtk_label_new("Search"), gtk_side_pick(2));
        }
        if (gtk_side_pick(3) == 0) {
            app->refs_page = gtk_label_new("refs");
            gtk_notebook_append_page(nb, app->refs_page, gtk_label_new("References"));
        }
        gtk_notebook_append_page(nb, gtk_label_new("other"), gtk_label_new("Other"));
        app->num_workspaces = 3;
        app->current_ws = 0;
        gtk_window_set_child(GTK_WINDOW(w.win), box);
        gtk_window_present(GTK_WINDOW(w.win));
        gtk_side_set_state(state_of, &w);
        gtk_side_settle(w.win);
        GString* s = g_string_new(NULL);
        gchar* st = state_of(&w);
        g_string_append(s, st);
        g_free(st);
        gchar* label = g_strdup_printf("round %u build", round);
        gtk_side_record(label, s->str);
        g_free(label);
        gint steps = 4 + gtk_side_pick(10);
        for (gint i = 0; i < steps; i++) {
            g_string_truncate(s, 0);
            gint what = gtk_side_pick(13);
            gboolean was_open = app->sysmon_page != NULL;
            switch (what) {
            case 0:
            case 1:
                g_string_append(s, "show");
                CALL(sysmon_tab_show)(app);
                break;
            case 2:
                g_string_append_printf(s, "close shown: %d", CALL(sysmon_tab_close_shown)(app));
                break;
            case 3:
                g_string_append(s, "close button");
                if (app->sysmon_page != NULL) g_signal_emit_by_name(close_button(app->sysmon_page), "clicked");
                break;
            case 4:
                g_string_append(s, "middle click");
                if (app->sysmon_page != NULL) middle_click(gtk_notebook_get_tab_label(nb, app->sysmon_page));
                break;
            case 5: {
                gint page = gtk_side_pick(gtk_notebook_get_n_pages(nb));
                g_string_append_printf(s, "page %d", page);
                gtk_notebook_set_current_page(nb, page);
                break;
            }
            case 6:
                g_string_append(s, "viewer hidden");
                gtk_widget_set_visible(app->viewer_box, FALSE);
                break;
            case 7:
            case 8:
                g_string_append(s, "wait 2.6 s");
                gtk_side_wait(w.win, 2600);
                break;
            case 9: {
                const gchar* f = GTK_SIDE_SOME(FILTERS);
                g_string_append_printf(s, "filter '%s'", f);
                GtkWidget* entry = app->sysmon_page != NULL ? find_type(app->sysmon_page, GTK_TYPE_SEARCH_ENTRY) : NULL;
                if (entry != NULL) {
                    gtk_editable_set_text(GTK_EDITABLE(entry), f);
                    g_signal_emit_by_name(entry, "search-changed");
                }
                break;
            }
            case 10: {
                gint k = gtk_side_pick(3);
                g_string_append_printf(s, "workspace %d hidden, current %d", k, app->current_ws);
                CALL(sysmon_tab_workspace_hidden)(app, &app->workspaces[k]);
                break;
            }
            case 11: {
                gint k = gtk_side_pick(3);
                g_string_append_printf(s, "workspace %d shown", k);
                CALL(sysmon_tab_workspace_shown)(app, &app->workspaces[k]);
                break;
            }
            default: {
                gint k = gtk_side_pick(3);
                app->current_ws = gtk_side_pick(3);
                g_string_append_printf(s, "workspace %d removed, current %d", k, app->current_ws);
                CALL(sysmon_tab_workspace_removed)(app, &app->workspaces[k]);
                CALL(sysmon_tab_workspace_removed)(NULL, &app->workspaces[k]);
                CALL(sysmon_tab_workspace_hidden)(app, NULL);
                CALL(sysmon_tab_workspace_shown)(NULL, NULL);
                CALL(sysmon_tab_show)(NULL);
                g_string_append_printf(s, " NULL: %d %d", CALL(sysmon_tab_is_open)(NULL), CALL(sysmon_tab_close_shown)(NULL));
                break;
            }
            }
            if (app->sysmon_page != NULL && !was_open) w.opened_at = g_get_monotonic_time();
            if (app->sysmon_page == NULL) w.opened_at = 0;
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
        for (gint k = 0; k < 3; k++) CALL(sysmon_tab_workspace_removed)(app, &app->workspaces[k]);
        gtk_window_destroy(GTK_WINDOW(w.win));
        gtk_side_wait(NULL, 50);
        /* app kept: a reading still running may hold the page */
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "sysmon_tab", run);
}
