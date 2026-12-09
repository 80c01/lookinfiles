/* Differential test of git_stash_view (tools/rust_difftest.sh
 * src/git/git_stash_view.c, EXTRA_LDFLAGS="-Wl,--wrap=g_task_run_in_thread
 * -Wl,--wrap=gtk_tooltip_set_text"), on the frame of gtk_side.h and
 * git_side.h (real repositories, the worker threads waited for).
 *
 * Each round: two repositories (git_side.h: stashes with and without
 * untracked files, annotated and lightweight tags, none at times), the view
 * in a window, most times on a repository from the start. Random steps: the
 * root set (either repository, NULL, a folder that is no repository), the
 * view hidden and shown again (read when shown), a stash or a tag made or
 * dropped, rows selected (a group, an entry, none), Enter on a row, clicks on
 * a group, the list keys (Left, Right, h, l, C-b, C-f, Ctrl+C, y, M-w in each
 * editor mode), the right click menu (its items clicked: the clipboard and
 * the notice), the read cancelled (at once after it started too), calls on
 * NULL. Compared after each step, the threads done: the widget tree of the
 * list rows and the header, the content shown (text in runs of tags), the
 * clipboard and the notices. The dates are relative to each side's time:
 * compared as they are (whole minutes apart at most).
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "git/git_stash_view.h"
#include "core/app_events.h"
#include "git_side.h"

GitStashView* c_git_stash_view_new(AppData* app);
GtkWidget* c_git_stash_view_widget(GitStashView* v);
void c_git_stash_view_set_root(GitStashView* v, const gchar* root);
void c_git_stash_view_cancel(GitStashView* v);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

typedef struct {
    GtkWidget* win;
    GitStashView* view;
    GtkWidget* widget;
    gchar* repos[2];
    gchar* other;
    AppData* app;
} World;

static gchar* clipboard_text(GtkWidget* w) {
    GdkClipboard* cb = gtk_widget_get_clipboard(w);
    GdkContentProvider* p = gdk_clipboard_get_content(cb);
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

/* The row widget (box in an expander) of the i-th row shown, or NULL */
static GtkWidget* row_box(GtkWidget* list, guint i) {
    GtkWidget* exp = widget_dump_nth(list, GTK_TYPE_TREE_EXPANDER, (gint)i);
    return exp != NULL ? gtk_tree_expander_get_child(GTK_TREE_EXPANDER(exp)) : NULL;
}

static void run(guint rounds) {
    static const guint KEYS[] = {GDK_KEY_Left, GDK_KEY_Right, GDK_KEY_h, GDK_KEY_l, GDK_KEY_b, GDK_KEY_f,
                                 GDK_KEY_c, GDK_KEY_y, GDK_KEY_w, GDK_KEY_KP_Left, GDK_KEY_KP_Right, GDK_KEY_x,
                                 GDK_KEY_c, GDK_KEY_y, GDK_KEY_w}; /* the copy keys twice as likely */
    static const GdkModifierType MODS[] = {0, 0, GDK_CONTROL_MASK, GDK_ALT_MASK, GDK_SHIFT_MASK};
    for (guint round = 0; round < rounds; round++) {
        World w = {0};
        for (gint i = 0; i < 2; i++) {
            gchar* name = g_strdup_printf("repo%d", i);
            w.repos[i] = gs_repo_new(name);
            g_free(name);
        }
        w.other = g_build_filename(gs_side_dir(), "not-a-repo", NULL);
        g_mkdir_with_parents(w.other, 0755);
        w.app = g_new0(AppData, 1);
        w.view = CALL(git_stash_view_new)(w.app);
        w.widget = CALL(git_stash_view_widget)(w.view);
        w.win = gtk_window_new();
        w.app->window = GTK_WINDOW(w.win);
        gtk_window_set_default_size(GTK_WINDOW(w.win), 500 + gtk_side_pick(400), 600);
        gtk_window_set_child(GTK_WINDOW(w.win), w.widget);
        if (gtk_side_pick(4) == 0) gtk_widget_set_visible(w.widget, FALSE);
        gtk_window_present(GTK_WINDOW(w.win));
        gs_idle(w.win);
        GtkWidget* list = widget_dump_nth(w.widget, GTK_TYPE_LIST_VIEW, 0);
        GtkSelectionModel* sel = gtk_list_view_get_model(GTK_LIST_VIEW(list));
        GString* s = g_string_new("build\n");
        gchar* label = g_strdup_printf("round %u build", round);
        record(&w, label, s);
        g_free(label);
        if (gtk_side_pick(4) != 0) { /* most rounds start on a repository */
            gint k = gtk_side_pick(2);
            g_string_append_printf(s, "start on %d\n", k);
            CALL(git_stash_view_set_root)(w.view, w.repos[k]);
            gs_idle(w.win);
            record(&w, "start", s);
        }
        gint steps = 4 + gtk_side_pick(14);
        for (gint i = 0; i < steps; i++) {
            gint what = gtk_side_pick(14);
            g_string_append_printf(s, "step %d: ", what);
            guint n = g_list_model_get_n_items(G_LIST_MODEL(sel));
            switch (what) {
            case 0:
            case 1: {
                gint k = gtk_side_pick(8);
                const gchar* root = k < 2 ? w.repos[k] : k == 2 ? NULL : k == 3 ? w.other : w.repos[k % 2];
                g_string_append_printf(s, "root %d", k);
                CALL(git_stash_view_set_root)(w.view, root);
                break;
            }
            case 2: {
                gboolean show = !gtk_widget_get_visible(w.widget) || gtk_side_pick(4) != 0;
                g_string_append_printf(s, "visible %d", show);
                gtk_widget_set_visible(w.widget, show);
                break;
            }
            case 3: {
                gint k = gtk_side_pick(2);
                gint c = gtk_side_pick(4);
                g_string_append_printf(s, "change %d in %d", c, k);
                if (c == 0) {
                    gs_write(w.repos[k], "README.md");
                    GS_GIT(w.repos[k], "stash", "push", "-q", "-m", "Made in a step");
                } else if (c == 1) {
                    GS_GIT(w.repos[k], "stash", "drop", "-q");
                } else if (c == 2) {
                    GS_GIT(w.repos[k], "tag", "-a", "step-tag", "-m", "Tag of a step\n\nIts body");
                } else {
                    GS_GIT(w.repos[k], "tag", "-d", "step-tag");
                }
                /* the view reads again when the Git tab reloads it */
                CALL(git_stash_view_set_root)(w.view, w.repos[k]);
                break;
            }
            case 4:
            case 5:
            case 6: {
                guint p = n > 0 && gtk_side_pick(6) != 0 ? (guint)gtk_side_pick((gint)n) : GTK_INVALID_LIST_POSITION;
                g_string_append_printf(s, "select %d of %u", (gint)p, n);
                gtk_single_selection_set_selected(GTK_SINGLE_SELECTION(sel), p);
                break;
            }
            case 7:
                if (n > 0) {
                    guint p = (guint)gtk_side_pick((gint)n);
                    g_string_append_printf(s, "activate %u", p);
                    g_signal_emit_by_name(list, "activate", p);
                }
                break;
            case 8:
                if (n > 0) {
                    guint p = (guint)gtk_side_pick((gint)n);
                    GtkWidget* box = row_box(list, p);
                    gint presses = 1 + gtk_side_pick(2);
                    g_string_append_printf(s, "press %u x%d: %d", p, presses, box != NULL);
                    if (box != NULL) gs_press(box, GDK_BUTTON_PRIMARY, presses, 5, 5);
                }
                break;
            case 9:
            case 10: {
                w.app->default_editor_mode = (EditorMode)gtk_side_pick(4);
                for (gint j = 0; j < 4; j++) { /* four keys in this mode */
                    guint key = KEYS[gtk_side_pick(G_N_ELEMENTS(KEYS))];
                    GdkModifierType mods = MODS[gtk_side_pick(G_N_ELEMENTS(MODS))];
                    gboolean handled = gs_key(list, 1, key, mods);
                    g_string_append_printf(s, "mode %d key %u mods %u: %d, ", w.app->default_editor_mode, key, mods,
                                           handled);
                }
                break;
            }
            case 11:
                if (n > 0) {
                    guint p = (guint)gtk_side_pick((gint)n);
                    GtkWidget* box = row_box(list, p);
                    g_string_append_printf(s, "menu %u: %d", p, box != NULL);
                    if (box == NULL) break;
                    gs_press(box, GDK_BUTTON_SECONDARY, 1, 4, 4);
                    GtkWidget* pop = widget_dump_nth(list, GTK_TYPE_POPOVER, 0);
                    g_string_append_printf(s, " popover %d", pop != NULL);
                    if (pop != NULL) {
                        gchar* d = widget_dump(pop);
                        g_string_append_printf(s, "\n%s", d);
                        g_free(d);
                        GtkWidget* item = widget_dump_nth(pop, GTK_TYPE_BUTTON, gtk_side_pick(3));
                        if (item != NULL) g_signal_emit_by_name(item, "clicked");
                        else gtk_popover_popdown(GTK_POPOVER(pop));
                    }
                }
                break;
            case 12:
                if (gtk_side_pick(2)) { /* a read started, cancelled at once */
                    gint k = gtk_side_pick(2);
                    g_string_append_printf(s, "set %d and cancel at once, ", k);
                    CALL(git_stash_view_set_root)(w.view, w.repos[k]);
                }
                g_string_append(s, "cancel");
                CALL(git_stash_view_cancel)(w.view);
                break;
            default:
                g_string_append(s, "on NULL");
                CALL(git_stash_view_set_root)(NULL, w.repos[0]);
                CALL(git_stash_view_cancel)(NULL);
                g_string_append_printf(s, " widget %p", (void*)CALL(git_stash_view_widget)(NULL));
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
    return gtk_side_main(argc, argv, "git_stash_view", run);
}
