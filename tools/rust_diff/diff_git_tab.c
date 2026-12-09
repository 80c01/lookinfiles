/* Differential test of git_tab (tools/rust_difftest.sh src/git/git_tab.c,
 * EXTRA_LDFLAGS="-Wl,--wrap=g_task_run_in_thread
 * -Wl,--wrap=gtk_tooltip_set_text"), on the frame of gtk_side.h and
 * git_side.h (real repositories, the worker threads waited for).
 *
 * Each round: two repositories (git_side.h) with sub-folders, the tab made by
 * git_tab_init() in a notebook of a window (a second page before it at
 * times). Random steps: git_tab_update() on a repository, a sub-folder, a
 * folder that is no repository, one whose .git points nowhere (git fails on
 * it: the count unknown), NULL; git_tab_reload() (base_dir set); the sidebar
 * view changed (Files, Bookmarks, Notes, Remote, Games); the view buttons
 * clicked; three v keys on the page (with the focus in a text field at times,
 * with modifiers); git_tab_show_history() on files and folders of the
 * repository shown, of the other one, outside, the root, NULL; the other
 * notebook page put in front; files changed (at times committed with the
 * History shown, then reloaded); calls on NULL; at the end git_tab_cleanup(),
 * twice. Compared after each step, the threads done: the switcher (labels,
 * the active button, the Changes count), the History's count, the page's
 * visibility, the view shown, the notebook's current page, the path chip of
 * the History, the notices. git_tab_page() of each side.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "git/git_tab.h"
#include "core/app_events.h"
#include "git_side.h"

void c_git_tab_init(AppData* app);
void c_git_tab_update(AppData* app, const gchar* dir);
void c_git_tab_reload(AppData* app);
void c_git_tab_show_history(AppData* app, const gchar* path);
GtkWidget* c_git_tab_page(AppData* app);
void c_git_tab_cleanup(AppData* app);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

typedef struct {
    GtkWidget* win;
    GtkWidget* notebook;
    gchar* repos[2];
    gchar* other;
    gchar* broken; /* a .git pointing nowhere: found, but git fails on it */
    AppData* app;
} World;

static void record(World* w, const gchar* label, GString* s) {
    GtkWidget* page = CALL(git_tab_page)(w->app);
    g_string_append_printf(s, "page %d visible %d current %d\n", page != NULL,
                           page != NULL && gtk_widget_get_visible(page),
                           gtk_notebook_get_current_page(GTK_NOTEBOOK(w->notebook)));
    if (page != NULL) {
        GtkWidget* stack = widget_dump_nth(page, GTK_TYPE_STACK, 0);
        g_string_append_printf(s, "view %s\n", gtk_stack_get_visible_child_name(GTK_STACK(stack)));
        for (gint i = 0; i < 5; i++) {
            GtkWidget* b = widget_dump_nth(page, GTK_TYPE_TOGGLE_BUTTON, i);
            g_string_append_printf(s, "button %d [%s] %d tip [%s]\n", i, gtk_button_get_label(GTK_BUTTON(b)),
                                   gtk_toggle_button_get_active(GTK_TOGGLE_BUTTON(b)),
                                   gtk_widget_get_tooltip_text(b));
        }
        GtkWidget* history = gtk_stack_get_child_by_name(GTK_STACK(stack), "history");
        GtkWidget* chip = widget_dump_nth(history, GTK_TYPE_LABEL, 1); /* the count, "History of", the path */
        GtkWidget* path = widget_dump_nth(history, GTK_TYPE_LABEL, 2);
        GtkWidget* count = widget_dump_nth(history, GTK_TYPE_LABEL, 0); /* read again on a reload */
        g_string_append_printf(s, "history count [%s]\n", gtk_label_get_text(GTK_LABEL(count)));
        g_string_append_printf(s, "history [%s] [%s] chip %d\n", gtk_label_get_text(GTK_LABEL(chip)),
                               gtk_label_get_text(GTK_LABEL(path)), gtk_widget_get_visible(gtk_widget_get_parent(chip)));
        GtkWidget* tab_label = gtk_notebook_get_tab_label(GTK_NOTEBOOK(w->notebook), page);
        gchar* d = widget_dump(tab_label);
        g_string_append(s, d);
        g_free(d);
    }
    gboolean undo = FALSE;
    const gchar* notice = app_notice_get(w->app, &undo, NULL);
    g_string_append_printf(s, "notice [%s]\n", notice != NULL ? notice : "(none)");
    gchar** parts = g_strsplit(s->str, gs_side_dir(), -1);
    gchar* joined = g_strjoinv("<side>", parts);
    g_strfreev(parts);
    gtk_side_record(label, joined);
    g_free(joined);
    g_string_truncate(s, 0);
}

/* A path for the steps: in a repository, outside, or NULL */
static gchar* some_path(World* w) {
    gint k = gtk_side_pick(11);
    if (k == 10) return g_strdup(w->broken);
    if (k == 9) return NULL;
    if (k == 8) return g_strdup(w->other);
    const gchar* root = w->repos[k % 2];
    static const gchar* const RELS[] = {"", "src", "src/util.c", "main.c", "deep/a/b", "missing.txt", ".", "src/"};
    return g_build_filename(root, RELS[gtk_side_pick(G_N_ELEMENTS(RELS))], NULL);
}

static void run(guint rounds) {
    for (guint round = 0; round < rounds; round++) {
        World w = {0};
        for (gint i = 0; i < 2; i++) {
            gchar* name = g_strdup_printf("repo%d", i);
            w.repos[i] = gs_repo_new(name);
            g_free(name);
            gchar* deep = g_build_filename(w.repos[i], "deep", "a", "b", NULL);
            g_mkdir_with_parents(deep, 0755);
            g_free(deep);
        }
        w.other = g_build_filename(gs_side_dir(), "not-a-repo", NULL);
        g_mkdir_with_parents(w.other, 0755);
        w.broken = g_build_filename(gs_side_dir(), "broken", NULL);
        g_mkdir_with_parents(w.broken, 0755);
        gchar* dotgit = g_build_filename(w.broken, ".git", NULL);
        gchar* nowhere = g_strdup_printf("gitdir: %s/nowhere\n", gs_side_dir());
        g_file_set_contents(dotgit, nowhere, -1, NULL);
        g_free(nowhere);
        g_free(dotgit);
        w.app = g_new0(AppData, 1);
        w.win = gtk_window_new();
        w.app->window = GTK_WINDOW(w.win);
        w.notebook = gtk_notebook_new();
        w.app->notebook = w.notebook;
        GtkWidget* first = gtk_label_new("Another page");
        if (gtk_side_pick(2)) gtk_notebook_append_page(GTK_NOTEBOOK(w.notebook), first, NULL);
        else first = NULL;
        gtk_window_set_default_size(GTK_WINDOW(w.win), 900, 700);
        gtk_window_set_child(GTK_WINDOW(w.win), w.notebook);
        w.app->base_dir = gtk_side_pick(3) == 0 ? NULL : g_strdup(w.repos[gtk_side_pick(2)]);
        gtk_window_present(GTK_WINDOW(w.win));
        if (gtk_side_pick(8) != 0) CALL(git_tab_init)(w.app);
        gs_idle(w.win);
        GString* s = g_string_new("build\n");
        gchar* label = g_strdup_printf("round %u build", round);
        record(&w, label, s);
        g_free(label);
        gint steps = 4 + gtk_side_pick(14);
        for (gint i = 0; i < steps; i++) {
            gint what = gtk_side_pick(11);
            g_string_append_printf(s, "step %d: ", what);
            GtkWidget* page = CALL(git_tab_page)(w.app);
            switch (what) {
            case 0:
            case 1: {
                gchar* p = some_path(&w);
                g_string_append_printf(s, "update [%s]", p != NULL ? p : "(null)");
                CALL(git_tab_update)(w.app, p);
                g_free(p);
                break;
            }
            case 2: {
                g_free(w.app->base_dir);
                w.app->base_dir = some_path(&w);
                g_string_append_printf(s, "reload [%s]", w.app->base_dir != NULL ? w.app->base_dir : "(null)");
                CALL(git_tab_reload)(w.app);
                break;
            }
            case 3:
                w.app->sidebar_view = gtk_side_pick(3) == 0 ? gtk_side_pick(5) : 0;
                g_string_append_printf(s, "sidebar %d", w.app->sidebar_view);
                break;
            case 4:
                if (page != NULL) {
                    gint b = gtk_side_pick(5);
                    g_string_append_printf(s, "button %d", b);
                    gtk_toggle_button_set_active(GTK_TOGGLE_BUTTON(widget_dump_nth(page, GTK_TYPE_TOGGLE_BUTTON, b)),
                                                 TRUE);
                }
                break;
            case 5:
                if (page != NULL) {
                    static const GdkModifierType MODS[] = {0, 0, GDK_CONTROL_MASK, GDK_SHIFT_MASK, GDK_ALT_MASK};
                    static const guint KEYS[] = {GDK_KEY_v, GDK_KEY_v, GDK_KEY_V, GDK_KEY_x};
                    GtkWidget* entry = widget_dump_nth(page, GTK_TYPE_SEARCH_ENTRY, 0);
                    gboolean in_entry = gtk_side_pick(2) == 0 && gtk_widget_get_mapped(entry);
                    if (in_entry) gtk_widget_grab_focus(entry);
                    else gtk_widget_grab_focus(widget_dump_nth(page, GTK_TYPE_TOGGLE_BUTTON, 0));
                    for (gint j = 0; j < 3; j++) { /* three keys: past the last view */
                        guint key = KEYS[gtk_side_pick(G_N_ELEMENTS(KEYS))];
                        GdkModifierType mods = MODS[gtk_side_pick(G_N_ELEMENTS(MODS))];
                        g_string_append_printf(s, "key %u mods %u in entry %d: %d, ", key, mods, in_entry,
                                               gs_key(page, 0, key, mods));
                    }
                }
                break;
            case 6:
            case 7: {
                gchar* p = some_path(&w);
                g_string_append_printf(s, "show history [%s]", p != NULL ? p : "(null)");
                CALL(git_tab_show_history)(w.app, p);
                g_free(p);
                break;
            }
            case 8:
                if (first != NULL) {
                    g_string_append(s, "other page");
                    gtk_notebook_set_current_page(GTK_NOTEBOOK(w.notebook), 0);
                }
                break;
            case 9: {
                gint k = gtk_side_pick(2);
                g_string_append_printf(s, "files changed in %d", k);
                gs_write(w.repos[k], "main.c");
                gs_write(w.repos[k], "new.txt");
                if (gtk_side_pick(2)) { /* its History shown, a commit, reloaded: the new commit listed */
                    g_string_append(s, ", committed and reloaded");
                    CALL(git_tab_update)(w.app, w.repos[k]);
                    CALL(git_tab_show_history)(w.app, w.repos[k]);
                    gs_idle(w.win);
                    GS_GIT(w.repos[k], "add", "-A");
                    GS_GIT(w.repos[k], "commit", "-q", "-m", "Committed behind the tab");
                    g_free(w.app->base_dir);
                    w.app->base_dir = g_strdup(w.repos[k]);
                    CALL(git_tab_reload)(w.app);
                }
                break;
            }
            default:
                g_string_append(s, "on NULL");
                CALL(git_tab_update)(NULL, w.repos[0]);
                CALL(git_tab_reload)(NULL);
                CALL(git_tab_show_history)(NULL, w.repos[0]);
                g_string_append_printf(s, " page %p", (void*)CALL(git_tab_page)(NULL));
                break;
            }
            gs_idle(w.win);
            g_string_append_c(s, '\n');
            label = g_strdup_printf("round %u step %d (%d)", round, i, what);
            record(&w, label, s);
            g_free(label);
        }
        CALL(git_tab_cleanup)(w.app);
        CALL(git_tab_cleanup)(w.app);
        g_string_append_printf(s, "after cleanup page %p\n", (void*)CALL(git_tab_page)(w.app));
        label = g_strdup_printf("round %u cleanup", round);
        gtk_side_record(label, s->str);
        g_free(label);
        g_string_free(s, TRUE);
        gtk_window_destroy(GTK_WINDOW(w.win));
        gs_idle(NULL);
        for (gint i = 0; i < 2; i++) g_free(w.repos[i]);
        g_free(w.other);
        g_free(w.broken);
        g_free(w.app->base_dir);
        app_events_free(w.app);
        g_free(w.app);
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "git_tab", run);
}
