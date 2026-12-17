/* Differential test of git_stats_view (tools/rust_difftest.sh
 * src/git/git_stats_view.c, EXTRA_LDFLAGS="-Wl,--wrap=g_task_run_in_thread
 * -Wl,--wrap=gtk_tooltip_set_text"), on the frame of gtk_side.h and
 * git_side.h (real repositories, the worker threads waited for).
 *
 * Each round: two repositories (git_side.h: commits by several authors in
 * several time zones, at times dozens of them, many authors, an unborn
 * branch), the view in a window, most times on a repository from the start.
 * Random steps: the root set (either repository, NULL, a folder that is no
 * repository; reload or not), the view hidden and shown again (read when
 * shown), commits made in a repository (some by many authors: the last line
 * of the authors; some up to 20, 21 or 22 authors, then shown), the reads
 * cancelled (at once after they started too), a repository made unreadable
 * (.git moved away) and shown, calls on NULL. Compared after each step, the
 * threads done: the widget tree (the summary, the sections, the authors'
 * grid, the Languages section), what the three charts draw (their statistics
 * are borrowed from the view); every message logged.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "git/git_stats_view.h"
#include "git_side.h"

GitStatsView* c_git_stats_view_new(AppData* app);
GtkWidget* c_git_stats_view_widget(GitStatsView* v);
void c_git_stats_view_set_root(GitStatsView* v, const gchar* root, gboolean reload);
void c_git_stats_view_cancel(GitStatsView* v);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

typedef struct {
    GtkWidget* win;
    GitStatsView* view;
    GtkWidget* widget;
    gchar* repos[2];
    gchar* other;
} World;

/* Commits by n authors (more than the view lists, at times) */
static void many_authors(const gchar* root, gint n) {
    for (gint i = 0; i < n; i++) {
        gchar* who = g_strdup_printf("--author=Author %02d <a%d@example.com>", gtk_side_pick(30), i);
        GS_GIT(root, "commit", "-q", "--allow-empty", who, "-m", "By another author");
        g_free(who);
    }
}

static void record(World* w, const gchar* label, GString* s) {
    gchar* d = widget_dump(w->widget);
    g_string_append(s, d);
    g_free(d);
    for (gint i = 0; i < 3; i++) {
        GtkWidget* chart = widget_dump_nth(w->widget, GTK_TYPE_DRAWING_AREA, i);
        gchar* r = widget_dump_render(chart);
        g_string_append_printf(s, "chart %d %s\n", i, r);
        g_free(r);
    }
    gtk_side_record(label, s->str);
    g_string_truncate(s, 0);
}

static void run(guint rounds) {
    for (guint round = 0; round < rounds; round++) {
        World w = {0};
        for (gint i = 0; i < 2; i++) {
            gchar* name = g_strdup_printf("repo%d", i);
            w.repos[i] = gs_repo_new(name);
            g_free(name);
            if (gtk_side_pick(3) == 0) many_authors(w.repos[i], 5 + gtk_side_pick(30));
        }
        w.other = g_build_filename(gs_side_dir(), "not-a-repo", NULL);
        g_mkdir_with_parents(w.other, 0755);
        AppData* app = g_new0(AppData, 1);
        w.view = CALL(git_stats_view_new)(app);
        w.widget = CALL(git_stats_view_widget)(w.view);
        w.win = gtk_window_new();
        gtk_window_set_default_size(GTK_WINDOW(w.win), 400 + gtk_side_pick(700), 500 + gtk_side_pick(300));
        GtkWidget* holder = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
        gtk_widget_set_can_target(holder, FALSE);
        gtk_box_append(GTK_BOX(holder), w.widget);
        gtk_window_set_child(GTK_WINDOW(w.win), holder);
        if (gtk_side_pick(8) == 0) gtk_widget_set_visible(w.widget, FALSE); /* hidden from the start */
        gtk_window_present(GTK_WINDOW(w.win));
        gs_idle(w.win);
        GString* s = g_string_new("build\n");
        gchar* label = g_strdup_printf("round %u build", round);
        record(&w, label, s);
        g_free(label);
        if (gtk_side_pick(4) != 0) { /* most rounds start on a repository */
            gint k = gtk_side_pick(2);
            g_string_append_printf(s, "start on %d\n", k);
            CALL(git_stats_view_set_root)(w.view, w.repos[k], FALSE);
            gs_idle(w.win);
            record(&w, "start", s);
        }
        gint steps = 4 + gtk_side_pick(8);
        for (gint i = 0; i < steps; i++) {
            gint what = gtk_side_pick(9);
            g_string_append_printf(s, "step %d: ", what);
            switch (what) {
            case 0:
            case 1:
            case 2: {
                gint k = gtk_side_pick(8);
                const gchar* root = k < 2 ? w.repos[k] : k == 2 ? NULL : k == 3 ? w.other : w.repos[k % 2];
                gboolean reload = gtk_side_pick(2);
                g_string_append_printf(s, "root %d reload %d", k, reload);
                CALL(git_stats_view_set_root)(w.view, root, reload);
                break;
            }
            case 3: {
                gboolean show = !gtk_widget_get_visible(w.widget) || gtk_side_pick(4) != 0;
                g_string_append_printf(s, "visible %d", show);
                gtk_widget_set_visible(w.widget, show);
                break;
            }
            case 4: {
                gint k = gtk_side_pick(2);
                g_string_append_printf(s, "commits in %d", k);
                if (gtk_side_pick(2) == 0) {
                    /* new authors up to 20, 21 or 22 in all: the edge of the list */
                    gchar* out = gs_git_out(w.repos[k], (const gchar* const[]){"shortlog", "-sn", "HEAD", NULL});
                    gint have = 0;
                    for (const gchar* c = out != NULL ? out : ""; *c != 0; c++) have += *c == '\n';
                    g_free(out);
                    static const gint WANT[] = {20, 21, 21, 22};
                    gint want = WANT[gtk_side_pick(4)];
                    for (gint i = have; i < want; i++) {
                        gchar* who = g_strdup_printf("--author=Edge %02d <edge%d@example.com>", i, i);
                        GS_GIT(w.repos[k], "commit", "-q", "--allow-empty", who, "-m", "At the edge");
                        g_free(who);
                    }
                    g_string_append_printf(s, " up to %d authors, shown", want);
                    CALL(git_stats_view_set_root)(w.view, w.repos[k], TRUE);
                } else {
                    many_authors(w.repos[k], 1 + gtk_side_pick(gtk_side_pick(3) == 0 ? 25 : 3));
                }
                break;
            }
            case 5:
                if (gtk_side_pick(2)) { /* a read started, cancelled at once */
                    gint k = gtk_side_pick(2);
                    g_string_append_printf(s, "set %d and cancel at once, ", k);
                    CALL(git_stats_view_set_root)(w.view, w.repos[k], TRUE);
                }
                g_string_append(s, "cancel");
                CALL(git_stats_view_cancel)(w.view);
                break;
            case 6:
                g_string_append(s, "on NULL");
                CALL(git_stats_view_set_root)(NULL, w.repos[0], TRUE);
                CALL(git_stats_view_cancel)(NULL);
                g_string_append_printf(s, " widget %p", (void*)CALL(git_stats_view_widget)(NULL));
                break;
            case 7: { /* the repository shown becomes unreadable, then is read again */
                gint k = gtk_side_pick(2);
                g_string_append_printf(s, "repository %d unreadable", k);
                gchar* git = g_build_filename(w.repos[k], ".git", NULL);
                gchar* away = g_build_filename(w.repos[k], ".git-away", NULL);
                g_rename(git, away);
                CALL(git_stats_view_set_root)(w.view, w.repos[k], TRUE);
                gs_idle(w.win);
                record(&w, "unreadable", s);
                g_rename(away, git);
                g_free(away);
                g_free(git);
                break;
            }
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
        g_free(app);
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "git_stats_view", run);
}
