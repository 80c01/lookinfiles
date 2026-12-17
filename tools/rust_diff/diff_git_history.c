/* Differential test of git_history (tools/rust_difftest.sh
 * src/git/git_history.c, EXTRA_LDFLAGS="-Wl,--wrap=g_task_run_in_thread
 * -Wl,--wrap=gtk_tooltip_set_text"), on the frame of gtk_side.h and
 * git_side.h (real repositories, the worker threads waited for).
 *
 * Each round: two repositories (git_side.h: up to a few hundred commits at
 * times, so more than a page, branches, merges, tags), the view in a window,
 * most times on a repository from the start. Random steps: the root set
 * (either repository, NULL, a folder that is no repository; reload or not),
 * the view hidden and shown again, the filter typed (words, hashes, none
 * matching, blank), a path filter (a file, a folder, "", NULL, the chip's
 * cross), All Branches toggled (button, the a key, the a key with the focus
 * in the filter), commits selected (the last ones: the next page), the list
 * scrolled to its end, the copy keys in each editor mode, the right-click
 * menu and its items, commits made (with up to 8 tags, shown or not), the
 * reads cancelled (at once after they started too), calls on NULL. Compared
 * after each step, the threads done: the count, the header and its pills, the
 * diff shown (in runs of tags), the rows (every cell of each commit: the
 * graph drawn, the pills and their tooltips), the Graph column's width and
 * visibility, the clipboard and the notices.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "git/git_history.h"
#include "core/app_events.h"
#include "git_side.h"

GitHistory* c_git_history_new(AppData* app);
GtkWidget* c_git_history_widget(GitHistory* h);
void c_git_history_set_root(GitHistory* h, const gchar* root, gboolean reload);
void c_git_history_set_path(GitHistory* h, const gchar* path);
void c_git_history_cancel(GitHistory* h);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

typedef struct {
    GtkWidget* win;
    GitHistory* view;
    GtkWidget* widget;
    gchar* repos[2];
    gchar* other;
    AppData* app;
} World;

static gchar* clipboard_text(GtkWidget* w) {
    GdkContentProvider* p = gdk_clipboard_get_content(gtk_widget_get_clipboard(w));
    if (p == NULL) return g_strdup("(none)");
    GValue v = G_VALUE_INIT;
    g_value_init(&v, G_TYPE_STRING);
    gchar* text = gdk_content_provider_get_value(p, &v, NULL) ? g_value_dup_string(&v) : g_strdup("(?)");
    g_value_unset(&v);
    return text;
}

static void record(World* w, const gchar* label, GString* s) {
    gchar* d = widget_dump(w->widget);
    g_string_append(s, d);
    g_free(d);
    GtkWidget* cv = widget_dump_nth(w->widget, GTK_TYPE_COLUMN_VIEW, 0);
    GListModel* cols = gtk_column_view_get_columns(GTK_COLUMN_VIEW(cv));
    GtkColumnViewColumn* graph = g_list_model_get_item(cols, 0);
    g_string_append_printf(s, "graph column %d width %d\n", gtk_column_view_column_get_visible(graph),
                           gtk_column_view_column_get_fixed_width(graph));
    g_object_unref(graph);
    for (gint i = 0; i < 4; i++) { /* the cells drawn (graph) */
        GtkWidget* area = widget_dump_nth(cv, GTK_TYPE_DRAWING_AREA, i);
        if (area == NULL) break;
        gchar* r = widget_dump_render(area);
        g_string_append_printf(s, "graph cell %d %s\n", i, r);
        g_free(r);
    }
    GtkWidget* text = widget_dump_nth(w->widget, GTK_TYPE_TEXT_VIEW, 0);
    gs_dump_buffer(s, gtk_text_view_get_buffer(GTK_TEXT_VIEW(text)), 40);
    gchar* cb = clipboard_text(w->win);
    gboolean undo = FALSE;
    const gchar* notice = app_notice_get(w->app, &undo, NULL);
    g_string_append_printf(s, "clipboard [%s] notice [%s]\n", cb, notice != NULL ? notice : "(none)");
    g_free(cb);
    gchar* clean = gs_no_hashes(s->str);
    gtk_side_record(label, clean);
    g_free(clean);
    g_string_truncate(s, 0);
}

static const gchar* const FILTERS[] = {"", "Commit", "commit 3", "main.c", "nothing-matches", "  ", "Ann", "side",
                                       "MERGE"};
static const gchar* const PATHS[] = {"main.c", "src", "src/util.c", "", NULL, "missing.txt", "été.py"};

/* A cell widget of row i of the column view (the first of the row) */
static GtkWidget* cell_of(GtkWidget* cv, gint i) {
    return widget_dump_nth(cv, GTK_TYPE_LABEL, i * 3 + gtk_side_pick(3));
}

/* A key to the key controllers of w in their order, until one handles it
 * (the navigation keys first, then the copy keys) */
static gboolean key_in_order(GtkWidget* w, guint keyval, GdkModifierType mods) {
    gboolean handled = FALSE;
    for (gint k = 0; !handled; k++) {
        GtkEventController* c = gs_controller(w, GTK_TYPE_EVENT_CONTROLLER_KEY, -1, k);
        if (c == NULL) break;
        g_signal_emit_by_name(c, "key-pressed", keyval, 0, mods, &handled);
    }
    return handled;
}

static void run(guint rounds) {
    for (guint round = 0; round < rounds; round++) {
        World w = {0};
        for (gint i = 0; i < 2; i++) {
            gchar* name = g_strdup_printf("repo%d", i);
            w.repos[i] = gs_repo_new(name);
            g_free(name);
            if (gtk_side_pick(5) == 0) { /* more than a page */
                gint n = 100 + gtk_side_pick(120);
                for (gint k = 0; k < n; k++) GS_GIT(w.repos[i], "commit", "-q", "--allow-empty", "-m", "Filler");
            }
        }
        w.other = g_build_filename(gs_side_dir(), "not-a-repo", NULL);
        g_mkdir_with_parents(w.other, 0755);
        w.app = g_new0(AppData, 1);
        w.view = CALL(git_history_new)(w.app);
        w.widget = CALL(git_history_widget)(w.view);
        w.win = gtk_window_new();
        w.app->window = GTK_WINDOW(w.win);
        gtk_window_set_default_size(GTK_WINDOW(w.win), 700 + gtk_side_pick(300), 600);
        gtk_window_set_child(GTK_WINDOW(w.win), w.widget);
        if (gtk_side_pick(4) == 0) gtk_widget_set_visible(w.widget, FALSE);
        gtk_window_present(GTK_WINDOW(w.win));
        gs_idle(w.win);
        GtkWidget* cv = widget_dump_nth(w.widget, GTK_TYPE_COLUMN_VIEW, 0);
        GtkSelectionModel* sel = gtk_column_view_get_model(GTK_COLUMN_VIEW(cv));
        GtkWidget* entry = widget_dump_nth(w.widget, GTK_TYPE_SEARCH_ENTRY, 0);
        GtkWidget* all = widget_dump_nth(w.widget, GTK_TYPE_TOGGLE_BUTTON, 0);
        GString* s = g_string_new("build\n");
        gchar* label = g_strdup_printf("round %u build", round);
        record(&w, label, s);
        g_free(label);
        if (gtk_side_pick(4) != 0) { /* most rounds start on a repository */
            gint k = gtk_side_pick(2);
            g_string_append_printf(s, "start on %d\n", k);
            CALL(git_history_set_root)(w.view, w.repos[k], FALSE);
            gs_idle(w.win);
            record(&w, "start", s);
        }
        gint steps = 4 + gtk_side_pick(14);
        for (gint i = 0; i < steps; i++) {
            gint what = gtk_side_pick(16);
            g_string_append_printf(s, "step %d: ", what);
            guint n = g_list_model_get_n_items(G_LIST_MODEL(sel));
            switch (what) {
            case 0:
            case 1: {
                gint k = gtk_side_pick(8);
                const gchar* root = k < 2 ? w.repos[k] : k == 2 ? NULL : k == 3 ? w.other : w.repos[k % 2];
                gboolean reload = gtk_side_pick(2);
                g_string_append_printf(s, "root %d reload %d", k, reload);
                CALL(git_history_set_root)(w.view, root, reload);
                break;
            }
            case 2: {
                gboolean show = !gtk_widget_get_visible(w.widget) || gtk_side_pick(4) != 0;
                g_string_append_printf(s, "visible %d", show);
                gtk_widget_set_visible(w.widget, show);
                break;
            }
            case 3: {
                const gchar* f = GTK_SIDE_SOME(FILTERS);
                g_string_append_printf(s, "filter [%s]", f);
                gtk_editable_set_text(GTK_EDITABLE(entry), f);
                g_signal_emit_by_name(entry, "search-changed");
                break;
            }
            case 4: {
                const gchar* p = PATHS[gtk_side_pick(G_N_ELEMENTS(PATHS))];
                g_string_append_printf(s, "path [%s]", p != NULL ? p : "(null)");
                CALL(git_history_set_path)(w.view, p);
                break;
            }
            case 5: {
                GtkWidget* chip = widget_dump_nth(w.widget, GTK_TYPE_BUTTON, 0);
                g_string_append(s, "chip cross");
                if (chip != NULL) g_signal_emit_by_name(chip, "clicked");
                break;
            }
            case 6: {
                gint how = gtk_side_pick(3);
                g_string_append_printf(s, "all branches %d", how);
                if (how == 0) {
                    gtk_toggle_button_set_active(GTK_TOGGLE_BUTTON(all), !gtk_toggle_button_get_active(GTK_TOGGLE_BUTTON(all)));
                } else {
                    if (how == 2) gtk_widget_grab_focus(entry);
                    else gtk_widget_grab_focus(cv);
                    GdkModifierType mods = gtk_side_pick(4) == 0 ? GDK_SHIFT_MASK : 0;
                    g_string_append_printf(s, " key: %d", gs_key(w.widget, 0, GDK_KEY_a, mods));
                }
                break;
            }
            case 7:
            case 8: {
                guint p = n == 0 ? GTK_INVALID_LIST_POSITION
                          : gtk_side_pick(3) == 0 ? n - 1 : (guint)gtk_side_pick((gint)n);
                g_string_append_printf(s, "select %d of %u", (gint)p, n);
                gtk_single_selection_set_selected(GTK_SINGLE_SELECTION(sel), p);
                break;
            }
            case 9: {
                GtkWidget* scroll = gtk_widget_get_parent(cv);
                GtkAdjustment* adj = gtk_scrolled_window_get_vadjustment(GTK_SCROLLED_WINDOW(scroll));
                g_string_append(s, "scroll to end");
                gtk_adjustment_set_value(adj, gtk_adjustment_get_upper(adj));
                g_signal_emit_by_name(adj, "value-changed");
                break;
            }
            case 10: {
                static const guint KEYS[] = {GDK_KEY_c, GDK_KEY_C, GDK_KEY_y, GDK_KEY_w, GDK_KEY_x};
                static const GdkModifierType MODS[] = {0, GDK_CONTROL_MASK, GDK_ALT_MASK, GDK_SHIFT_MASK};
                w.app->default_editor_mode = (EditorMode)gtk_side_pick(4);
                for (gint j = 0; j < 3; j++) { /* three keys in this mode */
                    guint key = KEYS[gtk_side_pick(G_N_ELEMENTS(KEYS))];
                    GdkModifierType mods = MODS[gtk_side_pick(G_N_ELEMENTS(MODS))];
                    gboolean handled = key_in_order(cv, key, mods);
                    g_string_append_printf(s, "mode %d key %u mods %u: %d, ", w.app->default_editor_mode, key, mods,
                                           handled);
                }
                break;
            }
            case 11:
                if (n > 0) {
                    GtkWidget* cell = cell_of(cv, gtk_side_pick((gint)MIN(n, 5u)));
                    g_string_append_printf(s, "menu: %d", cell != NULL);
                    if (cell == NULL) break;
                    w.app->default_editor_mode = (EditorMode)gtk_side_pick(4);
                    GtkWidget* target = cell;
                    while (target != NULL && gs_controller(target, GTK_TYPE_GESTURE_CLICK, 3, 0) == NULL) {
                        target = gtk_widget_get_parent(target);
                    }
                    if (target == NULL) break;
                    gs_press(target, 3, 1, 4, 4);
                    GtkWidget* pop = widget_dump_nth(cv, GTK_TYPE_POPOVER, 0);
                    g_string_append_printf(s, " popover %d", pop != NULL);
                    if (pop != NULL) {
                        gchar* d = widget_dump(pop);
                        g_string_append_printf(s, "\n%s", d);
                        g_free(d);
                        GtkWidget* item = widget_dump_nth(pop, GTK_TYPE_BUTTON, gtk_side_pick(3));
                        if (item != NULL) g_signal_emit_by_name(item, "clicked");
                    }
                }
                break;
            case 12: {
                gint k = gtk_side_pick(2);
                g_string_append_printf(s, "commit in %d", k);
                gs_write(w.repos[k], "main.c");
                GS_GIT(w.repos[k], "add", "main.c");
                GS_GIT(w.repos[k], "commit", "-q", "-m", "A new commit");
                gint tags = gtk_side_pick(2) ? 0 : 1 + gtk_side_pick(8); /* past the refs a row shows */
                for (gint t = 0; t < tags; t++) {
                    gchar* tag = g_strdup_printf("new-tag-%d", t);
                    GS_GIT(w.repos[k], "tag", tag);
                    g_free(tag);
                }
                g_string_append_printf(s, ", %d tags", tags);
                if (gtk_side_pick(2)) { /* shown */
                    g_string_append(s, ", shown");
                    CALL(git_history_set_root)(w.view, w.repos[k], TRUE);
                }
                break;
            }
            case 13:
                if (gtk_side_pick(2)) { /* a read started, cancelled at once */
                    gint k = gtk_side_pick(2);
                    g_string_append_printf(s, "set %d and cancel at once, ", k);
                    CALL(git_history_set_root)(w.view, w.repos[k], TRUE);
                }
                g_string_append(s, "cancel");
                CALL(git_history_cancel)(w.view);
                break;
            case 14:
                g_string_append(s, "on NULL");
                CALL(git_history_set_root)(NULL, w.repos[0], TRUE);
                CALL(git_history_set_path)(NULL, "x");
                CALL(git_history_cancel)(NULL);
                g_string_append_printf(s, " widget %p", (void*)CALL(git_history_widget)(NULL));
                break;
            default:
                g_string_append(s, "nothing");
                break;
            }
            gs_idle(w.win);
            g_string_append_c(s, '\n');
            label = g_strdup_printf("round %u step %d (%d)", round, i, what);
            record(&w, label, s);
            g_free(label);
        }
        g_string_free(s, TRUE);
        gtk_window_destroy(GTK_WINDOW(w.win));
        gs_idle(NULL);
        for (gint i = 0; i < 2; i++) g_free(w.repos[i]);
        g_free(w.other);
        app_events_free(w.app);
        g_free(w.app);
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "git_history", run);
}
