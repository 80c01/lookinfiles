/* Differential test of git_repo_view (tools/rust_difftest.sh
 * src/git/git_repo_view.c, EXTRA_LDFLAGS="-Wl,--wrap=g_task_run_in_thread
 * -Wl,--wrap=gtk_tooltip_set_text"), on the frame of gtk_side.h and
 * git_side.h (real repositories, the worker threads waited for).
 *
 * Each round: two repositories (git_side.h: an identity, a signing key at
 * times, remotes with and without a push URL and a secret in the URL,
 * branches without upstream), the view in a window, a global config in the
 * side's HOME at times (an identity, an overridden setting; the sides' own
 * HOME), most times on a repository from the start. Random steps: the root
 * set (either repository, NULL, a folder that is no repository; reload or
 * not), the view hidden and shown again (read when shown), settings changed
 * (an identity unset, a remote added, signing on, main given an upstream up
 * to date, behind, ahead, both or gone, then shown), the filter typed (words,
 * none matching, upper and mixed case, blank), the Edit buttons clicked (the
 * event and the path asked recorded), the read cancelled (at once after it
 * started too), calls on NULL. Compared after each step, the threads done:
 * the widget tree (every label, its classes and tooltip, the buttons'
 * sensitivity) and the paths asked; every message logged.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "git/git_repo_view.h"
#include "core/app_events.h"
#include "git_side.h"

GitRepoView* c_git_repo_view_new(AppData* app);
GtkWidget* c_git_repo_view_widget(GitRepoView* v);
void c_git_repo_view_set_root(GitRepoView* v, const gchar* root, gboolean reload);
void c_git_repo_view_cancel(GitRepoView* v);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static GString* asked;

static void on_edit(AppData* app) {
    g_string_append_printf(asked, "[edit %s]", app->edit_request_path != NULL ? app->edit_request_path : "(null)");
}

typedef struct {
    GtkWidget* win;
    GitRepoView* view;
    GtkWidget* widget;
    gchar* repos[2];
    gchar* other;
} World;

static const gchar* const FILTERS[] = {"", "user", "remote origin", "URL", "  ", "nothing-matches-this", "core.",
                                       "branch main", "Side USER", "Core.Bare", "ORIGIN"};

static void record(World* w, const gchar* label, GString* s) {
    gchar* d = widget_dump(w->widget);
    g_string_append(s, d);
    g_free(d);
    g_string_append_printf(s, "asked %s\n", asked->str);
    g_string_truncate(asked, 0);
    /* The paths hold the side's own folder: replaced */
    gchar** parts = g_strsplit(s->str, gs_side_dir(), -1);
    gchar* joined = g_strjoinv("<side>", parts);
    g_strfreev(parts);
    gtk_side_record(label, joined);
    g_free(joined);
    g_string_truncate(s, 0);
}

/* The global config of the side: in its own HOME (the sides run at once) */
static void global_config(void) {
    gchar* path = g_build_filename(g_getenv("HOME"), ".gitconfig", NULL);
    switch (gtk_side_pick(3)) {
    case 0: g_unlink(path); break;
    case 1:
        g_file_set_contents(path, "[user]\n\tname = Global Name\n\temail = global@example.com\n[core]\n\teditor = vi\n",
                            -1, NULL);
        break;
    default: g_file_set_contents(path, "[core]\n\tautocrlf = input\n[init]\n\tdefaultBranch = main\n", -1, NULL); break;
    }
    g_free(path);
}

static void run(guint rounds) {
    asked = g_string_new(NULL);
    gchar* home = g_build_filename(gs_side_dir(), "home", NULL);
    g_mkdir_with_parents(home, 0700);
    g_setenv("HOME", home, TRUE);
    g_free(home);
    for (guint round = 0; round < rounds; round++) {
        World w = {0};
        global_config();
        for (gint i = 0; i < 2; i++) {
            gchar* name = g_strdup_printf("repo%d", i);
            w.repos[i] = gs_repo_new(name);
            g_free(name);
        }
        w.other = g_build_filename(gs_side_dir(), "not-a-repo", NULL);
        g_mkdir_with_parents(w.other, 0755);
        AppData* app = g_new0(AppData, 1);
        app_events_subscribe(app, APP_EVENT_EDIT_PATH, on_edit);
        w.view = CALL(git_repo_view_new)(app);
        w.widget = CALL(git_repo_view_widget)(w.view);
        w.win = gtk_window_new();
        gtk_window_set_default_size(GTK_WINDOW(w.win), 300 + gtk_side_pick(600), 500);
        GtkWidget* holder = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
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
            CALL(git_repo_view_set_root)(w.view, w.repos[k], FALSE);
            gs_idle(w.win);
            record(&w, "start", s);
        }
        gint steps = 4 + gtk_side_pick(12);
        for (gint i = 0; i < steps; i++) {
            gint what = gtk_side_pick(11);
            g_string_append_printf(s, "step %d: ", what);
            switch (what) {
            case 0:
            case 1:
            case 2: {
                gint k = gtk_side_pick(8);
                const gchar* root = k < 2 ? w.repos[k] : k == 2 ? NULL : k == 3 ? w.other : w.repos[k % 2];
                gboolean reload = gtk_side_pick(2);
                g_string_append_printf(s, "root %d reload %d", k, reload);
                CALL(git_repo_view_set_root)(w.view, root, reload);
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
                gint c = gtk_side_pick(2) == 0 ? gtk_side_pick(5) : 5 + gtk_side_pick(5); /* half upstreams */
                g_string_append_printf(s, "config %d in %d", c, k);
                /* an upstream needs the remote (added unless there) */
                if (c >= 5) GS_GIT(w.repos[k], "remote", "add", "origin", "https://user:secret@example.com/repo.git");
                switch (c) {
                case 5: /* an upstream behind: origin/main one commit past HEAD */
                case 6: /* an upstream ahead and behind: past HEAD~1 */
                case 7: { /* an upstream ahead: at HEAD~1 */
                    const gchar* base = c == 7 ? "HEAD~1" : c == 6 ? "HEAD~1^{tree}" : "HEAD^{tree}";
                    gchar* out = c == 7 ? NULL
                                        : gs_git_out(w.repos[k], (const gchar* const[]){"commit-tree", base, "-p",
                                                                                         c == 6 ? "HEAD~1" : "HEAD",
                                                                                         "-m", "Upstream", NULL});
                    if (out != NULL) g_strstrip(out);
                    GS_GIT(w.repos[k], "update-ref", "refs/remotes/origin/main", out != NULL ? out : base);
                    GS_GIT(w.repos[k], "config", "branch.main.remote", "origin");
                    GS_GIT(w.repos[k], "config", "branch.main.merge", "refs/heads/main");
                    g_free(out);
                    break;
                }
                case 9: /* an upstream up to date */
                    GS_GIT(w.repos[k], "update-ref", "refs/remotes/origin/main", "HEAD");
                    GS_GIT(w.repos[k], "config", "branch.main.remote", "origin");
                    GS_GIT(w.repos[k], "config", "branch.main.merge", "refs/heads/main");
                    break;
                case 8: /* an upstream gone */
                    GS_GIT(w.repos[k], "config", "branch.main.remote", "origin");
                    GS_GIT(w.repos[k], "config", "branch.main.merge", "refs/heads/gone");
                    break;
                case 0: GS_GIT(w.repos[k], "config", "--unset", "user.email"); break;
                case 1: GS_GIT(w.repos[k], "remote", "add", "up", "https://example.net/up.git"); break;
                case 2: GS_GIT(w.repos[k], "config", "commit.gpgsign", "true"); break;
                case 3: global_config(); break;
                default: GS_GIT(w.repos[k], "config", "user.name", "Ünïcode Näme"); break;
                }
                if (c >= 5) { /* the upstream changed: shown */
                    g_string_append(s, ", shown");
                    CALL(git_repo_view_set_root)(w.view, w.repos[k], TRUE);
                }
                break;
            }
            case 5:
            case 6: {
                GtkWidget* entry = widget_dump_nth(w.widget, GTK_TYPE_SEARCH_ENTRY, 0);
                const gchar* f = GTK_SIDE_SOME(FILTERS);
                g_string_append_printf(s, "filter [%s]", f);
                gtk_editable_set_text(GTK_EDITABLE(entry), f);
                g_signal_emit_by_name(entry, "search-changed");
                break;
            }
            case 7: {
                gint b = gtk_side_pick(2);
                GtkWidget* button = widget_dump_nth(w.widget, GTK_TYPE_BUTTON, b);
                g_string_append_printf(s, "edit %d sensitive %d", b, gtk_widget_get_sensitive(button));
                g_signal_emit_by_name(button, "clicked");
                break;
            }
            case 8:
                if (gtk_side_pick(2)) { /* a read started, cancelled at once */
                    gint k = gtk_side_pick(2);
                    g_string_append_printf(s, "set %d and cancel at once, ", k);
                    CALL(git_repo_view_set_root)(w.view, w.repos[k], TRUE);
                }
                g_string_append(s, "cancel");
                CALL(git_repo_view_cancel)(w.view);
                break;
            case 9:
                g_string_append(s, "on NULL");
                CALL(git_repo_view_set_root)(NULL, w.repos[0], TRUE);
                CALL(git_repo_view_cancel)(NULL);
                g_string_append_printf(s, " widget %p", (void*)CALL(git_repo_view_widget)(NULL));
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
        app_events_free(app);
        g_free(app);
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "git_repo_view", run);
}
