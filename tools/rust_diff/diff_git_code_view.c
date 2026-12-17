/* Differential test of git_code_view (tools/rust_difftest.sh
 * src/git/git_code_view.c, EXTRA_LDFLAGS="-Wl,--wrap=g_task_run_in_thread
 * -Wl,--wrap=gtk_tooltip_set_text"), on the frame of gtk_side.h and
 * git_side.h (real repositories, the worker threads waited for).
 *
 * Each round: two repositories (git_side.h: files of several languages,
 * binary ones, an unborn branch at times), the section in a window, most
 * times on a repository from the start. Random steps: the root set (either
 * repository, NULL, a folder that is no repository; reload or not), the
 * section hidden and shown again (read when shown), a commit made in a
 * repository (then a reload), the files of many languages committed, the read
 * cancelled (at once after it started too), the tooltips of the bar asked
 * across it, calls on NULL. Compared after each step, the threads done: the
 * widget tree (the summary, the table), what the bar and the swatches draw,
 * the tooltips; every message logged.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "git/git_code_view.h"
#include "git_side.h"

GitCodeView* c_git_code_view_new(void);
GtkWidget* c_git_code_view_widget(GitCodeView* v);
void c_git_code_view_set_root(GitCodeView* v, const gchar* root, gboolean reload);
void c_git_code_view_cancel(GitCodeView* v);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

typedef struct {
    GtkWidget* win;
    GitCodeView* view;
    GtkWidget* widget;
    gchar* repos[2];
    gchar* other;
} World;

static const gchar* const EXTS[] = {"c", "h", "py", "rs", "js", "ts", "go", "java", "rb", "md", "txt", "sh",
                                    "css", "html", "json", "toml", "yaml", "lua", "php", "kt", "swift", "zig"};

/* Files of many languages, committed */
static void many_languages(const gchar* root) {
    gint n = 5 + gtk_side_pick(30);
    for (gint i = 0; i < n; i++) {
        gchar* f = g_strdup_printf("lang/f%d.%s", i, EXTS[gtk_side_pick(G_N_ELEMENTS(EXTS))]);
        gs_write(root, f);
        GS_GIT(root, "add", "--", f);
        g_free(f);
    }
    GS_GIT(root, "commit", "-q", "-m", "Many languages");
}

static void record(World* w, const gchar* label, GString* s) {
    gchar* d = widget_dump(w->widget);
    g_string_append(s, d);
    g_free(d);
    /* the bar and the swatches of the table */
    for (gint i = 0;; i++) {
        GtkWidget* area = widget_dump_nth(w->widget, GTK_TYPE_DRAWING_AREA, i);
        if (area == NULL) break;
        gchar* r = widget_dump_render(area);
        g_string_append_printf(s, "area %d %dx%d %s\n", i, gtk_widget_get_width(area), gtk_widget_get_height(area), r);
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
            if (gtk_side_pick(3) == 0) many_languages(w.repos[i]);
        }
        w.other = g_build_filename(gs_side_dir(), "not-a-repo", NULL);
        g_mkdir_with_parents(w.other, 0755);
        w.view = CALL(git_code_view_new)();
        w.widget = CALL(git_code_view_widget)(w.view);
        w.win = gtk_window_new();
        gtk_window_set_default_size(GTK_WINDOW(w.win), 300 + gtk_side_pick(600), 400);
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
            CALL(git_code_view_set_root)(w.view, w.repos[k], FALSE);
            gs_idle(w.win);
            record(&w, "start", s);
        }
        gint steps = 4 + gtk_side_pick(10);
        for (gint i = 0; i < steps; i++) {
            gint what = gtk_side_pick(10);
            g_string_append_printf(s, "step %d: ", what);
            switch (what) {
            case 0:
            case 1:
            case 2: {
                gint k = gtk_side_pick(8);
                const gchar* root = k < 2 ? w.repos[k] : k == 2 ? NULL : k == 3 ? w.other : w.repos[k % 2];
                gboolean reload = gtk_side_pick(2);
                g_string_append_printf(s, "root %d reload %d", k, reload);
                CALL(git_code_view_set_root)(w.view, root, reload);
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
                g_string_append_printf(s, "commit in %d", k);
                if (gtk_side_pick(2)) {
                    many_languages(w.repos[k]);
                } else {
                    gs_write(w.repos[k], "extra.c");
                    GS_GIT(w.repos[k], "add", "extra.c");
                    GS_GIT(w.repos[k], "commit", "-q", "-m", "Extra");
                }
                break;
            }
            case 5:
                if (gtk_side_pick(2)) { /* a read started, cancelled at once */
                    gint k = gtk_side_pick(2);
                    g_string_append_printf(s, "set %d and cancel at once, ", k);
                    CALL(git_code_view_set_root)(w.view, w.repos[k], TRUE);
                }
                g_string_append(s, "cancel");
                CALL(git_code_view_cancel)(w.view);
                break;
            case 6:
            case 7: {
                GtkWidget* bar = widget_dump_nth(w.widget, GTK_TYPE_DRAWING_AREA, 0);
                gint width = gtk_widget_get_width(bar);
                g_string_append_printf(s, "tooltips width %d\n", width);
                for (gint x = -2; x < width + 4; x += 3 + gtk_side_pick(20)) {
                    gs_query_tooltip(bar, x, 6, gtk_side_pick(10) == 0, s);
                }
                break;
            }
            case 8:
                g_string_append(s, "on NULL");
                CALL(git_code_view_set_root)(NULL, w.repos[0], TRUE);
                CALL(git_code_view_cancel)(NULL);
                g_string_append_printf(s, " widget %p", (void*)CALL(git_code_view_widget)(NULL));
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
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "git_code_view", run);
}
