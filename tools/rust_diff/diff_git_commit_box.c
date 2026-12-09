/* Differential test of git_commit_box (tools/rust_difftest.sh
 * src/git/git_commit_box.c, EXTRA_LDFLAGS="-Wl,--wrap=g_task_run_in_thread
 * -Wl,--wrap=gtk_tooltip_set_text"), on the frame of gtk_side.h and
 * git_side.h (real repositories, the worker threads waited for).
 *
 * Each round: two repositories (git_side.h: a history or none, files staged
 * or not), a commit box in a window, most times on a repository from the
 * start. Random steps: the root set (either repository, NULL, a folder that
 * is no repository), the count of staged files set, a message typed (empty,
 * blank, one line, several, wide characters), Amend toggled (the message of
 * HEAD offered when the message is empty; a message typed before it comes),
 * the Commit button clicked, Ctrl+Enter, Esc and other keys on the message,
 * an error shown (NULL too), the message focused, every call on NULL.
 * Compared after each step, the threads done: the widget tree (the button's
 * label and sensitivity, the placeholder, the status and its class), the
 * message, the callbacks called (committed with its short hash, leave), the
 * subject of HEAD of each repository; every message logged. The hashes of the
 * commits made here hold each side's time: runs of hexadecimal digits are
 * "<hex>".
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "git/git_commit_box.h"
#include "git_side.h"

GitCommitBox* c_git_commit_box_new(AppData* app, GitCommittedFunc committed, GitCommitLeaveFunc leave,
                                   gpointer data);
GtkWidget* c_git_commit_box_widget(GitCommitBox* b);
void c_git_commit_box_set_root(GitCommitBox* b, const gchar* root);
void c_git_commit_box_set_staged(GitCommitBox* b, guint n);
void c_git_commit_box_focus(GitCommitBox* b);
void c_git_commit_box_show_error(GitCommitBox* b, const gchar* text);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static GString* calls;

static void on_committed(const gchar* short_id, gpointer data) {
    g_string_append_printf(calls, "[committed %d %s]", GPOINTER_TO_INT(data), short_id);
}

static void on_leave(gpointer data) {
    g_string_append_printf(calls, "[leave %d]", GPOINTER_TO_INT(data));
}

typedef struct {
    GtkWidget* win;
    GitCommitBox* box;
    GtkWidget* widget;
    gchar* repos[2];
    gchar* other;
} World;

static const gchar* const MESSAGES[] = {"", " ", "  \n\t", "Fix the bug", "Subject\n\nBody of the message\nmore",
                                        "日本語のメッセージ", "# a comment line\nReal subject", "x"};

static void record(World* w, const gchar* label, GString* s) {
    gchar* d = widget_dump(w->widget);
    g_string_append(s, d);
    g_free(d);
    GtkWidget* view = widget_dump_nth(w->widget, GTK_TYPE_TEXT_VIEW, 0);
    gs_dump_buffer(s, gtk_text_view_get_buffer(GTK_TEXT_VIEW(view)), 20);
    for (gint i = 0; i < 2; i++) {
        gchar* subject = gs_git_out(w->repos[i], (const gchar* const[]){"log", "-1", "--format=%s", NULL});
        g_string_append_printf(s, "HEAD %d: %s", i, subject != NULL ? subject : "(none)\n");
        g_free(subject);
    }
    g_string_append_printf(s, "calls %s\n", calls->str);
    g_string_truncate(calls, 0);
    gchar* clean = gs_no_hashes(s->str);
    gtk_side_record(label, clean);
    g_free(clean);
    g_string_truncate(s, 0);
}

static void run(guint rounds) {
    calls = g_string_new(NULL);
    for (guint round = 0; round < rounds; round++) {
        World w = {0};
        for (gint i = 0; i < 2; i++) {
            gchar* name = g_strdup_printf("repo%d", i);
            w.repos[i] = gs_repo_new(name);
            g_free(name);
            if (gtk_side_pick(2) == 0) { /* something staged */
                gs_write(w.repos[i], "staged.txt");
                GS_GIT(w.repos[i], "add", "staged.txt");
            }
        }
        w.other = g_build_filename(gs_side_dir(), "not-a-repo", NULL);
        g_mkdir_with_parents(w.other, 0755);
        AppData* app = g_new0(AppData, 1);
        w.box = CALL(git_commit_box_new)(app, gtk_side_pick(5) == 0 ? NULL : on_committed,
                                          gtk_side_pick(5) == 0 ? NULL : on_leave, GINT_TO_POINTER(7));
        w.widget = CALL(git_commit_box_widget)(w.box);
        w.win = gtk_window_new();
        gtk_window_set_default_size(GTK_WINDOW(w.win), 300 + gtk_side_pick(400), 200);
        gtk_window_set_child(GTK_WINDOW(w.win), w.widget);
        gtk_window_present(GTK_WINDOW(w.win));
        gs_idle(w.win);
        GString* s = g_string_new("build\n");
        gchar* label = g_strdup_printf("round %u build", round);
        record(&w, label, s);
        g_free(label);
        GtkWidget* view = widget_dump_nth(w.widget, GTK_TYPE_TEXT_VIEW, 0);
        GtkWidget* amend = widget_dump_nth(w.widget, GTK_TYPE_CHECK_BUTTON, 0);
        GtkWidget* button = widget_dump_nth(w.widget, GTK_TYPE_BUTTON, 0);
        if (gtk_side_pick(4) != 0) { /* most rounds start on a repository */
            gint k = gtk_side_pick(2);
            guint n = (guint)gtk_side_pick(3);
            g_string_append_printf(s, "start on %d staged %u\n", k, n);
            CALL(git_commit_box_set_root)(w.box, w.repos[k]);
            CALL(git_commit_box_set_staged)(w.box, n);
            gs_idle(w.win);
            record(&w, "start", s);
        }
        gint steps = 4 + gtk_side_pick(12);
        for (gint i = 0; i < steps; i++) {
            gint what = gtk_side_pick(13);
            g_string_append_printf(s, "step %d: ", what);
            switch (what) {
            case 0: {
                gint k = gtk_side_pick(5);
                const gchar* root = k < 2 ? w.repos[k] : k == 2 ? NULL : k == 3 ? w.other : w.repos[0];
                g_string_append_printf(s, "root %d", k);
                CALL(git_commit_box_set_root)(w.box, root);
                break;
            }
            case 1: {
                guint n = gtk_side_pick(4) == 0 ? 0 : (guint)gtk_side_pick(5);
                g_string_append_printf(s, "staged %u", n);
                CALL(git_commit_box_set_staged)(w.box, n);
                break;
            }
            case 2:
            case 3: {
                const gchar* m = GTK_SIDE_SOME(MESSAGES);
                g_string_append_printf(s, "type [%s]", m);
                gtk_text_buffer_set_text(gtk_text_view_get_buffer(GTK_TEXT_VIEW(view)), m, -1);
                break;
            }
            case 4: {
                gboolean on = gtk_side_pick(3) != 0;
                g_string_append_printf(s, "amend %d", on);
                gtk_check_button_set_active(GTK_CHECK_BUTTON(amend), on);
                break;
            }
            case 5:
                g_string_append(s, "click Commit");
                g_signal_emit_by_name(button, "clicked");
                break;
            case 6: {
                static const guint KEYS[] = {GDK_KEY_Return, GDK_KEY_KP_Enter, GDK_KEY_Escape, GDK_KEY_a, GDK_KEY_q};
                static const GdkModifierType MODS[] = {0, GDK_CONTROL_MASK, GDK_SHIFT_MASK, GDK_ALT_MASK,
                                                       GDK_CONTROL_MASK | GDK_SHIFT_MASK, GDK_CONTROL_MASK};
                guint key = KEYS[gtk_side_pick(G_N_ELEMENTS(KEYS))];
                GdkModifierType mods = MODS[gtk_side_pick(G_N_ELEMENTS(MODS))];
                gboolean handled = gs_key(view, 0, key, mods);
                g_string_append_printf(s, "key %u mods %u: %d", key, mods, handled);
                break;
            }
            case 7: {
                static const gchar* const ERRORS[] = {"", "error: cannot lock ref", "Ünïcode\nsecond line"};
                const gchar* e = gtk_side_pick(4) == 0 ? NULL : GTK_SIDE_SOME(ERRORS);
                g_string_append_printf(s, "error [%s]", e != NULL ? e : "(null)");
                CALL(git_commit_box_show_error)(w.box, e);
                break;
            }
            case 8:
                g_string_append(s, "focus");
                CALL(git_commit_box_focus)(w.box);
                g_string_append_printf(s, " has focus %d", gtk_widget_has_focus(view));
                break;
            case 9:
                g_string_append(s, "on NULL");
                CALL(git_commit_box_set_root)(NULL, w.repos[0]);
                CALL(git_commit_box_set_staged)(NULL, 3);
                CALL(git_commit_box_focus)(NULL);
                CALL(git_commit_box_show_error)(NULL, "x");
                g_string_append_printf(s, " widget %p", (void*)CALL(git_commit_box_widget)(NULL));
                break;
            case 10: { /* something new staged in a repository */
                gint k = gtk_side_pick(2);
                g_string_append_printf(s, "stage in %d", k);
                gs_write(w.repos[k], "more.txt");
                GS_GIT(w.repos[k], "add", "more.txt");
                break;
            }
            case 11: { /* Amend checked on an empty message, then typed in before HEAD's message comes */
                gtk_text_buffer_set_text(gtk_text_view_get_buffer(GTK_TEXT_VIEW(view)), "", -1);
                gtk_check_button_set_active(GTK_CHECK_BUTTON(amend), FALSE);
                gtk_check_button_set_active(GTK_CHECK_BUTTON(amend), TRUE);
                gboolean type = gtk_side_pick(2);
                g_string_append_printf(s, "amend on empty, typed %d", type);
                if (type) gtk_text_buffer_set_text(gtk_text_view_get_buffer(GTK_TEXT_VIEW(view)), "Typed at once", -1);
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
    return gtk_side_main(argc, argv, "git_commit_box", run);
}
