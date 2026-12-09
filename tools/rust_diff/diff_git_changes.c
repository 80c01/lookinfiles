/* Differential test of git_changes (tools/rust_difftest.sh
 * src/git/git_changes.c, EXTRA_LDFLAGS="-Wl,--wrap=g_task_run_in_thread
 * -Wl,--wrap=gtk_tooltip_set_text"), on the frame of gtk_side.h and
 * git_side.h (real repositories, the worker threads waited for).
 *
 * Each round: two repositories (git_side.h: files modified, staged, deleted,
 * renamed, untracked, binary; at times a clean work tree or an unborn
 * branch), the view in a window (inside the dialog overlay of dialog.h), most
 * times on a repository from the start. Random steps: the root set (either
 * repository, NULL, a folder that is no repository), the view hidden and
 * shown again (hidden: the count only), files changed behind the view then
 * read again, or restored and the file selected again (not read again), rows
 * selected, Enter on a row (a file: its preview asked; a group: folded),
 * clicks on a group, the keys s, u, d, Delete, c, Left, Right (and their
 * keypad keys), h, l, C-b, C-f (C-B, C-F too) in each editor mode, three at
 * once (at times s, u and d only, on files changed: a write still running; at
 * times the folding keys only), the right-click menu and its items, the
 * confirmation of a discard answered (Discard or Cancel), the commit box used
 * (a message and Ctrl+Enter), the reads cancelled (at once after they started
 * too), calls on NULL. Compared after each step, the threads done: the widget
 * tree (the groups, the rows, the summary, the header, the commit box), the
 * patch shown, the callbacks (counted, written), the events emitted with the
 * preview path asked, the dialog's text, the status of each repository (git
 * status --porcelain), every message logged.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "git/git_changes.h"
#include "core/app_events.h"
#include "widgets/dialog.h"
#include "git_side.h"

GitChanges* c_git_changes_new(AppData* app, GitChangesCountFunc counted, gpointer data);
GtkWidget* c_git_changes_widget(GitChanges* c);
void c_git_changes_set_root(GitChanges* c, const gchar* root);
void c_git_changes_set_written(GitChanges* c, GitChangesWrittenFunc written, gpointer data);
void c_git_changes_cancel(GitChanges* c);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static GString* calls;
static GtkWidget* window;
static gint answer; /* the next confirmation: 0 Cancel, 1 Discard, 2 Escape */
static guint answer_timer;

static void on_counted(guint n, gpointer data) {
    g_string_append_printf(calls, "[counted %d %u]", GPOINTER_TO_INT(data), n);
}

static void on_written(gpointer data) {
    g_string_append_printf(calls, "[written %d]", GPOINTER_TO_INT(data));
}

static void on_status(AppData* app) {
    (void)app;
    g_string_append(calls, "[git status changed]");
}

static void on_stale(AppData* app) {
    (void)app;
    g_string_append(calls, "[preview stale]");
}

static void on_preview(AppData* app) {
    g_string_append_printf(calls, "[preview %s %d]", app->preview_request_path, app->preview_request_line);
}

/* Answer the confirmation dialog shown (each of them: two discards in one
 * step ask twice) */
static gboolean answer_dialog(gpointer data) {
    (void)data;
    GtkWidget* dlg = widget_dump_nth(window, APP_TYPE_DIALOG, 0);
    if (dlg == NULL || g_object_get_data(G_OBJECT(dlg), "answered") != NULL) return G_SOURCE_CONTINUE;
    g_object_set_data(G_OBJECT(dlg), "answered", GINT_TO_POINTER(1));
    gchar* d = widget_dump(dlg);
    g_string_append_printf(calls, "[dialog\n%s]", d);
    g_free(d);
    app_dialog_response(APP_DIALOG(dlg), answer == 1 ? APP_RESPONSE_OK
                                         : answer == 0 ? APP_RESPONSE_CANCEL
                                                       : APP_RESPONSE_DELETE_EVENT);
    return G_SOURCE_CONTINUE;
}

typedef struct {
    GtkWidget* win;
    GitChanges* view;
    GtkWidget* widget;
    gchar* repos[2];
    gchar* other;
    AppData* app;
} World;

/* GTK's own: the phase of a scrolled window's pan gesture (capture when
 * one way only scrolls: when the layout is done, a frame apart at times);
 * the warning of the list finalized with its menu still a child (a view
 * destroyed with its menu open, as the C does), whose type name GTK reads
 * from the object being finalized (garbage, not even UTF-8: "(null)") */
static void drop_gtk_own(void) {
    static GRegex* finalizing;
    if (finalizing == NULL)
        finalizing = g_regex_new("\\[log 16 (\\(null\\)|Finalizing [^\\]]*children left:[^\\]]*)\\]", G_REGEX_RAW, 0, NULL);
    gchar* plain = g_regex_replace_literal(finalizing, gtk_side_log->str, -1, 0, "[log 16 finalized with a child left]",
                                           0, NULL);
    if (plain != NULL) g_string_assign(gtk_side_log, plain);
    g_free(plain);
}

static void record(World* w, const gchar* label, GString* s) {
    drop_gtk_own();
    gchar* d = widget_dump(w->widget);
    static GRegex* pan;
    if (pan == NULL) pan = g_regex_new("GtkGesturePan/[0-9]", 0, 0, NULL);
    gchar* no_pan = g_regex_replace_literal(pan, d, -1, 0, "GtkGesturePan", 0, NULL);
    g_free(d);
    d = no_pan;
    g_string_append(s, d);
    g_free(d);
    GtkWidget* text = widget_dump_nth(w->widget, GTK_TYPE_TEXT_VIEW, 1);
    gs_dump_buffer(s, gtk_text_view_get_buffer(GTK_TEXT_VIEW(text)), 40);
    for (gint i = 0; i < 2; i++) {
        gchar* st = gs_git_out(w->repos[i], (const gchar* const[]){"status", "--porcelain", NULL});
        g_string_append_printf(s, "status %d:\n%s", i, st != NULL ? st : "(none)\n");
        g_free(st);
    }
    g_string_append_printf(s, "calls %s\n", calls->str);
    g_string_truncate(calls, 0);
    gchar** parts = g_strsplit(s->str, gs_side_dir(), -1);
    gchar* joined = g_strjoinv("<side>", parts);
    g_strfreev(parts);
    gchar* clean = gs_no_hashes(joined);
    gtk_side_record(label, clean);
    g_free(clean);
    g_free(joined);
    g_string_truncate(s, 0);
}

static GtkWidget* row_box(GtkWidget* list, guint i) {
    GtkWidget* exp = widget_dump_nth(list, GTK_TYPE_TREE_EXPANDER, (gint)i);
    return exp != NULL ? gtk_tree_expander_get_child(GTK_TREE_EXPANDER(exp)) : NULL;
}

static void run(guint rounds) {
    static const guint KEYS[] = {GDK_KEY_s, GDK_KEY_u, GDK_KEY_d, GDK_KEY_Delete, GDK_KEY_c, GDK_KEY_Left,
                                 GDK_KEY_Right, GDK_KEY_h, GDK_KEY_l, GDK_KEY_b, GDK_KEY_f, GDK_KEY_x,
                                 GDK_KEY_KP_Delete, GDK_KEY_KP_Left, GDK_KEY_KP_Right, GDK_KEY_B, GDK_KEY_F};
    static const GdkModifierType MODS[] = {0, 0, 0, GDK_CONTROL_MASK, GDK_SHIFT_MASK, GDK_ALT_MASK};
    calls = g_string_new(NULL);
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
        app_events_subscribe(w.app, APP_EVENT_GIT_STATUS_CHANGED, on_status);
        app_events_subscribe(w.app, APP_EVENT_PREVIEW_STALE, on_stale);
        app_events_subscribe(w.app, APP_EVENT_PREVIEW_PATH, on_preview);
        w.view = CALL(git_changes_new)(w.app, gtk_side_pick(6) == 0 ? NULL : on_counted, GINT_TO_POINTER(3));
        if (gtk_side_pick(4) != 0) CALL(git_changes_set_written)(w.view, on_written, GINT_TO_POINTER(4));
        w.widget = CALL(git_changes_widget)(w.view);
        w.win = window = gtk_window_new();
        w.app->window = GTK_WINDOW(w.win);
        gtk_window_set_default_size(GTK_WINDOW(w.win), 600 + gtk_side_pick(300), 700);
        gtk_window_set_child(GTK_WINDOW(w.win), app_dialog_window_overlay_new(w.widget));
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
            CALL(git_changes_set_root)(w.view, w.repos[k]);
            gs_idle(w.win);
            record(&w, "start", s);
        }
        gint steps = 4 + gtk_side_pick(14);
        for (gint i = 0; i < steps; i++) {
            gint what = gtk_side_pick(15);
            g_string_append_printf(s, "step %d: ", what);
            guint n = g_list_model_get_n_items(G_LIST_MODEL(sel));
            answer = gtk_side_pick(3);
            answer_timer = g_timeout_add(30, answer_dialog, NULL);
            switch (what) {
            case 0:
            case 1: {
                gint k = gtk_side_pick(8);
                const gchar* root = k < 2 ? w.repos[k] : k == 2 ? NULL : k == 3 ? w.other : w.repos[k % 2];
                g_string_append_printf(s, "root %d", k);
                CALL(git_changes_set_root)(w.view, root);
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
                if (gtk_side_pick(2) == 0) { /* restored behind the view, not read again: the file selected again */
                    /* nothing staged, a tracked file changed: the first group is Changes */
                    GS_GIT(w.repos[k], "reset", "-q");
                    gchar* readme = g_build_filename(w.repos[k], "README.md", NULL);
                    g_file_set_contents(readme, "Changed, then restored\n", -1, NULL);
                    g_free(readme);
                    CALL(git_changes_set_root)(w.view, w.repos[k]);
                    gs_idle(w.win);
                    guint p = gtk_side_pick(4) != 0 ? 1 : 0; /* its first file, or the group */
                    g_string_append_printf(s, "files restored in %d, row %u", k, p);
                    gtk_single_selection_set_selected(GTK_SINGLE_SELECTION(sel), p);
                    gs_idle(w.win);
                    GS_GIT(w.repos[k], "checkout", "-q", "--", ".");
                    gtk_single_selection_set_selected(GTK_SINGLE_SELECTION(sel), GTK_INVALID_LIST_POSITION);
                    gs_idle(w.win);
                    gtk_single_selection_set_selected(GTK_SINGLE_SELECTION(sel), p);
                    break;
                }
                g_string_append_printf(s, "files changed in %d", k);
                for (gint j = 1 + gtk_side_pick(3); j > 0; j--) gs_write(w.repos[k], GS_FILES[gtk_side_pick(G_N_ELEMENTS(GS_FILES))]);
                if (gtk_side_pick(2)) GS_GIT(w.repos[k], "add", "-A");
                CALL(git_changes_set_root)(w.view, w.repos[k]);
                break;
            }
            case 4:
            case 5: {
                guint p = n > 0 && gtk_side_pick(6) != 0 ? (guint)gtk_side_pick((gint)n) : GTK_INVALID_LIST_POSITION;
                g_string_append_printf(s, "select %d of %u", (gint)p, n);
                gtk_single_selection_set_selected(GTK_SINGLE_SELECTION(sel), p);
                break;
            }
            case 6:
                if (n > 0) {
                    guint p = (guint)gtk_side_pick((gint)n);
                    g_string_append_printf(s, "activate %u", p);
                    g_signal_emit_by_name(list, "activate", p);
                }
                break;
            case 7:
                if (n > 0) {
                    guint p = (guint)gtk_side_pick((gint)n);
                    GtkWidget* box = row_box(list, p);
                    gint presses = 1 + gtk_side_pick(2);
                    g_string_append_printf(s, "press %u x%d: %d", p, presses, box != NULL);
                    if (box != NULL) gs_press(box, GDK_BUTTON_PRIMARY, presses, 5, 5);
                }
                break;
            case 8:
            case 9:
            case 10: {
                w.app->default_editor_mode = (EditorMode)gtk_side_pick(4);
                static const guint WRITES[] = {GDK_KEY_s, GDK_KEY_u, GDK_KEY_d};
                static const guint FOLDS[] = {GDK_KEY_Left, GDK_KEY_Right, GDK_KEY_KP_Left, GDK_KEY_KP_Right, GDK_KEY_h,
                                              GDK_KEY_l, GDK_KEY_b, GDK_KEY_f, GDK_KEY_B, GDK_KEY_F};
                gint kind = gtk_side_pick(3); /* 0: writes only, one still running at the next; 1: folds only */
                gboolean writes = kind == 0;
                if (writes) { /* on files changed (some staged), read */
                    gint k = gtk_side_pick(2);
                    g_string_append_printf(s, "writes in %d, ", k);
                    for (gint j = 1 + gtk_side_pick(2); j > 0; j--) {
                        const gchar* f = GS_FILES[gtk_side_pick(G_N_ELEMENTS(GS_FILES))];
                        gs_write(w.repos[k], f);
                        if (gtk_side_pick(2)) GS_GIT(w.repos[k], "add", "--", f);
                    }
                    CALL(git_changes_set_root)(w.view, w.repos[k]);
                    gs_idle(w.win);
                    n = g_list_model_get_n_items(G_LIST_MODEL(sel));
                }
                if (n > 0 && (kind != 2 || gtk_side_pick(2))) { /* a row selected first */
                    guint p = (guint)gtk_side_pick((gint)n);
                    g_string_append_printf(s, "select %u, ", p);
                    gtk_single_selection_set_selected(GTK_SINGLE_SELECTION(sel), p);
                }
                for (gint j = 0; j < 3; j++) { /* three keys in this mode, a write may still run */
                    guint key = writes      ? WRITES[gtk_side_pick(3)]
                                : kind == 1 ? FOLDS[gtk_side_pick(G_N_ELEMENTS(FOLDS))]
                                            : KEYS[gtk_side_pick(G_N_ELEMENTS(KEYS))];
                    GdkModifierType mods = writes      ? 0
                                           : kind == 1 ? (gtk_side_pick(2) ? GDK_CONTROL_MASK : 0)
                                                       : MODS[gtk_side_pick(G_N_ELEMENTS(MODS))];
                    gboolean handled = gs_key(list, 1, key, mods);
                    g_string_append_printf(s, "mode %d key %u mods %u answer %d: %d, ", w.app->default_editor_mode, key,
                                           mods, answer, handled);
                }
                break;
            }
            case 11:
                if (n > 0) {
                    guint p = (guint)gtk_side_pick((gint)n);
                    GtkWidget* box = row_box(list, p);
                    g_string_append_printf(s, "menu %u answer %d: %d", p, answer, box != NULL);
                    if (box == NULL) break;
                    gs_press(box, GDK_BUTTON_SECONDARY, 1, 4, 4);
                    GtkWidget* pop = widget_dump_nth(list, GTK_TYPE_POPOVER, 0);
                    if (pop != NULL) {
                        gchar* d = widget_dump(pop);
                        g_string_append_printf(s, "\n%s", d);
                        g_free(d);
                        GtkWidget* item = widget_dump_nth(pop, GTK_TYPE_BUTTON, gtk_side_pick(4));
                        if (item != NULL && gtk_widget_get_sensitive(item)) g_signal_emit_by_name(item, "clicked");
                    }
                }
                break;
            case 12: {
                GtkWidget* msg = widget_dump_nth(w.widget, GTK_TYPE_TEXT_VIEW, 0);
                g_string_append(s, "commit");
                gtk_text_buffer_set_text(gtk_text_view_get_buffer(GTK_TEXT_VIEW(msg)),
                                         gtk_side_pick(4) == 0 ? "" : "Commit from the view", -1);
                g_string_append_printf(s, ": %d", gs_key(msg, 0, GDK_KEY_Return, GDK_CONTROL_MASK));
                break;
            }
            case 13:
                if (gtk_side_pick(2)) { /* a read started, cancelled at once */
                    gint k = gtk_side_pick(2);
                    g_string_append_printf(s, "set %d and cancel at once, ", k);
                    CALL(git_changes_set_root)(w.view, w.repos[k]);
                }
                g_string_append(s, "cancel");
                CALL(git_changes_cancel)(w.view);
                break;
            default:
                g_string_append(s, "on NULL");
                CALL(git_changes_set_root)(NULL, w.repos[0]);
                CALL(git_changes_set_written)(NULL, on_written, NULL);
                CALL(git_changes_cancel)(NULL);
                g_string_append_printf(s, " widget %p", (void*)CALL(git_changes_widget)(NULL));
                break;
            }
            gs_idle(w.win);
            if (answer_timer != 0) g_source_remove(answer_timer);
            answer_timer = 0;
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
    return gtk_side_main(argc, argv, "git_changes", run);
}
