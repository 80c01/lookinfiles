/* Shared by the differential tests of the views of the Git tab
 * (tools/rust_diff/diff_git_*.c, on the frame of gtk_side.h):
 *
 * - real repositories made with git in the side's own folder (the sides
 *   share DIFF_DIR), the same on both sides: fixed identities and dates
 *   (a date that grows with each commit), so the same hashes; commits by a
 *   few authors in several time zones, branches, a merge, tags (annotated
 *   and lightweight), stashes, remotes, settings, then changes left in the
 *   work tree (modified, staged, deleted, renamed, untracked, binary);
 * - the worker threads waited for: g_task_run_in_thread() wrapped (link
 *   with EXTRA_LDFLAGS="-Wl,--wrap=g_task_run_in_thread"), gs_idle() runs
 *   the main loop until no task runs and nothing is pending;
 * - the text of the tooltips set by gtk_tooltip_set_text() (with
 *   -Wl,--wrap=gtk_tooltip_set_text), the gestures and key controllers
 *   of a widget, a text buffer as text in runs of the same tags. */
#ifndef GIT_SIDE_H
#define GIT_SIDE_H

#include "gtk_side.h"

#include <glib/gstdio.h>

/* --- Worker threads */

static gint gs_running;

void __real_g_task_run_in_thread(GTask* task, GTaskThreadFunc func);
void __wrap_g_task_run_in_thread(GTask* task, GTaskThreadFunc func);

static void gs_trampoline(GTask* task, gpointer source, gpointer data, GCancellable* cancellable) {
    GTaskThreadFunc func = g_object_get_data(G_OBJECT(task), "gs-func");
    func(task, source, data, cancellable);
    g_atomic_int_add(&gs_running, -1);
}

void __wrap_g_task_run_in_thread(GTask* task, GTaskThreadFunc func) {
    g_atomic_int_inc(&gs_running);
    g_object_set_data(G_OBJECT(task), "gs-func", (gpointer)func);
    __real_g_task_run_in_thread(task, gs_trampoline);
}

/* The main loop run until no task runs and nothing is pending (10 s at
 * most), then two frames of win (NULL: none) */
/* GTK's debug message of each frame that draws a symbolic icon: their
 * count is the frames' (as in diff_notes.c) */
static inline void gs_drop_frame_messages(void) {
    static const gchar NOISE[] = "[log 128 snapshot symbolic icon using mask]";
    gchar* at;
    while ((at = strstr(gtk_side_log->str, NOISE)) != NULL) {
        g_string_erase(gtk_side_log, at - gtk_side_log->str, sizeof NOISE - 1);
    }
}

static inline void gs_idle(GtkWidget* win) {
    gint64 end = g_get_monotonic_time() + 10 * G_USEC_PER_SEC;
    gint quiet = 0;
    while (quiet < 20 && g_get_monotonic_time() < end) {
        gdk_display_sync(gdk_display_get_default());
        gboolean busy = FALSE;
        for (gint i = 0; i < 200 && g_main_context_iteration(NULL, FALSE); i++) busy = TRUE;
        if (busy || g_atomic_int_get(&gs_running) > 0) {
            quiet = 0;
            g_usleep(500);
        } else {
            quiet++;
            g_usleep(200);
        }
    }
    if (win != NULL) widget_dump_frames(win, 2);
    for (gint i = 0; i < 5; i++) g_main_context_iteration(NULL, FALSE);
    gs_drop_frame_messages();
}

/* --- Tooltips */

static GString* gs_tooltip_text;

void __real_gtk_tooltip_set_text(GtkTooltip* tooltip, const gchar* text);
void __wrap_gtk_tooltip_set_text(GtkTooltip* tooltip, const gchar* text);
void __wrap_gtk_tooltip_set_text(GtkTooltip* tooltip, const gchar* text) {
    if (gs_tooltip_text == NULL) gs_tooltip_text = g_string_new(NULL);
    g_string_append_printf(gs_tooltip_text, "[tooltip %s]", text != NULL ? text : "(null)");
    __real_gtk_tooltip_set_text(tooltip, text);
}

/* Ask w for its tooltip at (x, y): its answer and text, appended to s */
static inline void gs_query_tooltip(GtkWidget* w, gint x, gint y, gboolean keyboard, GString* s) {
    if (gs_tooltip_text == NULL) gs_tooltip_text = g_string_new(NULL);
    g_string_truncate(gs_tooltip_text, 0);
    GtkTooltip* tooltip = g_object_new(GTK_TYPE_TOOLTIP, NULL);
    gboolean shown = FALSE;
    g_signal_emit_by_name(w, "query-tooltip", x, y, keyboard, tooltip, &shown);
    g_object_unref(tooltip);
    g_string_append_printf(s, "query %d,%d: %d %s\n", x, y, shown, gs_tooltip_text->str);
}

/* --- Controllers */

/* The controller of w of type (the n-th of that type; for GtkGestureClick,
 * of button when button >= 0) */
static inline GtkEventController* gs_controller(GtkWidget* w, GType type, gint button, gint n) {
    GListModel* list = gtk_widget_observe_controllers(w);
    GtkEventController* found = NULL;
    for (guint i = 0; i < g_list_model_get_n_items(list) && found == NULL; i++) {
        GtkEventController* c = g_list_model_get_item(list, i);
        if (G_TYPE_CHECK_INSTANCE_TYPE(c, type) &&
            (button < 0 || !GTK_IS_GESTURE_SINGLE(c) ||
             (gint)gtk_gesture_single_get_button(GTK_GESTURE_SINGLE(c)) == button)) {
            if (n-- == 0) found = c;
        }
        g_object_unref(c);
    }
    g_object_unref(list);
    return found;
}

/* A press of n clicks at (x, y) on w's GtkGestureClick of button */
static inline void gs_press(GtkWidget* w, gint button, gint n, gdouble x, gdouble y) {
    GtkEventController* c = gs_controller(w, GTK_TYPE_GESTURE_CLICK, button, 0);
    if (c != NULL) g_signal_emit_by_name(c, "pressed", n, x, y);
}

/* A key on w's k-th key controller: handled or not */
static inline gboolean gs_key(GtkWidget* w, gint k, guint keyval, GdkModifierType mods) {
    GtkEventController* c = gs_controller(w, GTK_TYPE_EVENT_CONTROLLER_KEY, -1, k);
    gboolean handled = FALSE;
    if (c != NULL) g_signal_emit_by_name(c, "key-pressed", keyval, 0, mods, &handled);
    return handled;
}

/* --- Text */

/* The text of buf in runs of the same tags ([tags] text), at most max
 * runs, each cut to 200 bytes */
static inline void gs_dump_buffer(GString* s, GtkTextBuffer* buf, gint max) {
    GtkTextIter it;
    gtk_text_buffer_get_start_iter(buf, &it);
    g_string_append_printf(s, "buffer %d chars %d lines:", gtk_text_buffer_get_char_count(buf),
                           gtk_text_buffer_get_line_count(buf));
    gint runs = 0;
    while (!gtk_text_iter_is_end(&it) && runs < max) {
        GtkTextIter next = it;
        if (!gtk_text_iter_forward_to_tag_toggle(&next, NULL)) gtk_text_buffer_get_end_iter(buf, &next);
        GSList* tags = gtk_text_iter_get_tags(&it);
        g_string_append(s, " [");
        for (GSList* l = tags; l != NULL; l = l->next) {
            gchar* name = NULL;
            g_object_get(l->data, "name", &name, NULL);
            g_string_append_printf(s, "%s,", name);
            g_free(name);
        }
        g_slist_free(tags);
        gchar* text = gtk_text_iter_get_text(&it, &next);
        if (strlen(text) > 200) {
            g_string_append_printf(s, "] %zu bytes %.100s...%s", strlen(text), text, text + strlen(text) - 100);
        } else {
            g_string_append_printf(s, "] %s", text);
        }
        g_free(text);
        it = next;
        runs++;
    }
    g_string_append_c(s, '\n');
}

/* text with each run of 7 or more hexadecimal digits made "<hex>" (the
 * hashes of commits made at each side's own time) */
static inline gchar* gs_no_hashes(const gchar* text) {
    static GRegex* hex;
    if (hex == NULL) hex = g_regex_new("\\b[0-9a-f]{7,40}\\b", 0, 0, NULL);
    return g_regex_replace_literal(hex, text, -1, 0, "<hex>", 0, NULL);
}

/* --- Repositories */

/* The side's own folder (made once) */
static inline const gchar* gs_side_dir(void) {
    static gchar* dir;
    if (dir == NULL) {
        dir = g_strdup_printf("%s/git-side%d", gtk_side_dir, gtk_side_me); /* side<N>: the record files */
        g_mkdir_with_parents(dir, 0700);
    }
    return dir;
}

/* The date of the next commit: grows with each one */
static gint64 gs_clock = 1600000000;

static const gchar* const GS_AUTHORS[] = {"Ann Lee <ann@example.com>", "Bob <bob@example.org>",
                                          "Chloé Dupré <chloe@example.fr>", "李 <li@example.cn>"};
static const gchar* const GS_ZONES[] = {"+0000", "+0100", "-0500", "+0530", "+0900", "-0800"};

/* git with args (NULL-terminated) in dir, fixed identity and dates; its
 * output (stdout), or NULL */
static inline gchar* gs_git_out(const gchar* dir, const gchar* const* args) {
    GPtrArray* argv = g_ptr_array_new();
    static const gchar* const PRE[] = {"git", "-c", "core.autocrlf=false", "-c", "commit.gpgsign=false",
                                       "-c", "tag.gpgsign=false", "-c", "init.defaultBranch=main", "-c",
                                       "core.quotepath=false", "-c", "advice.detachedHead=false"};
    for (gsize i = 0; i < G_N_ELEMENTS(PRE); i++) g_ptr_array_add(argv, (gpointer)PRE[i]);
    for (gsize i = 0; args[i] != NULL; i++) g_ptr_array_add(argv, (gpointer)args[i]);
    g_ptr_array_add(argv, NULL);
    const gchar* author = GS_AUTHORS[gtk_side_pick(G_N_ELEMENTS(GS_AUTHORS))];
    gchar* name = g_strndup(author, strchr(author, '<') - author - 1);
    gchar* email = g_strndup(strchr(author, '<') + 1, strchr(author, '>') - strchr(author, '<') - 1);
    gs_clock += 3600 + gtk_side_pick(86400 * 3);
    gchar* date = g_strdup_printf("%" G_GINT64_FORMAT " %s", gs_clock, GS_ZONES[gtk_side_pick(G_N_ELEMENTS(GS_ZONES))]);
    gchar** env = g_get_environ();
    env = g_environ_setenv(env, "GIT_AUTHOR_NAME", name, TRUE);
    env = g_environ_setenv(env, "GIT_AUTHOR_EMAIL", email, TRUE);
    env = g_environ_setenv(env, "GIT_COMMITTER_NAME", "Committer", TRUE);
    env = g_environ_setenv(env, "GIT_COMMITTER_EMAIL", "c@example.com", TRUE);
    env = g_environ_setenv(env, "GIT_AUTHOR_DATE", date, TRUE);
    env = g_environ_setenv(env, "GIT_COMMITTER_DATE", date, TRUE);
    env = g_environ_setenv(env, "GIT_CONFIG_NOSYSTEM", "1", TRUE);
    gchar* out = NULL;
    gint status = 0;
    g_spawn_sync(dir, (gchar**)argv->pdata, env, G_SPAWN_SEARCH_PATH | G_SPAWN_STDERR_TO_DEV_NULL, NULL, NULL, &out,
                 NULL, &status, NULL);
    g_strfreev(env);
    g_free(date);
    g_free(email);
    g_free(name);
    g_ptr_array_unref(argv);
    return out;
}

static inline void gs_git(const gchar* dir, const gchar* const* args) {
    g_free(gs_git_out(dir, args));
}

#define GS_GIT(dir, ...) gs_git(dir, (const gchar* const[]){__VA_ARGS__, NULL})

static const gchar* const GS_FILES[] = {"README.md", "main.c", "src/util.c", "src/util.h", "docs/guide.txt",
                                        "été.py", "with space.rs", "Makefile", "data/table.csv", "lib/x.js"};

/* Write a file of the repository at root: text of a few random lines (or
 * binary, or empty) */
static inline void gs_write(const gchar* root, const gchar* rel) {
    gchar* path = g_build_filename(root, rel, NULL);
    gchar* parent = g_path_get_dirname(path);
    g_mkdir_with_parents(parent, 0755);
    GString* s = g_string_new(NULL);
    gint kind = gtk_side_pick(12);
    if (kind == 0) {
        for (gint i = 0; i < 64; i++) g_string_append_c(s, (gchar)gtk_side_pick(256));
        g_string_append_c(s, '\0');
    } else if (kind != 1) {
        gint n = 1 + gtk_side_pick(kind == 2 ? 300 : 12);
        for (gint i = 0; i < n; i++) {
            if (gtk_side_pick(6) == 0) g_string_append(s, "\n");
            else g_string_append_printf(s, "line %d of %s: %d\n", i, rel, gtk_side_pick(5));
        }
    }
    g_file_set_contents(path, s->str, (gssize)s->len, NULL);
    g_string_free(s, TRUE);
    g_free(parent);
    g_free(path);
}

/* A new repository in the side's folder (name: its folder there), with a
 * random history (none: an unborn branch) and random changes; its path */
static inline gchar* gs_repo_new(const gchar* name) {
    gchar* root = g_build_filename(gs_side_dir(), name, NULL);
    gchar* rm[] = {"rm", "-rf", root, NULL};
    g_spawn_sync(NULL, rm, NULL, G_SPAWN_SEARCH_PATH, NULL, NULL, NULL, NULL, NULL, NULL);
    g_mkdir_with_parents(root, 0755);
    GS_GIT(root, "init", "-q");
    GS_GIT(root, "config", "user.name", "Side User");
    GS_GIT(root, "config", "user.email", "user@example.com");
    if (gtk_side_pick(3) == 0) GS_GIT(root, "config", "user.signingkey", "ABCDEF12");
    if (gtk_side_pick(3) == 0) GS_GIT(root, "config", "commit.gpgsign", "false");
    if (gtk_side_pick(2) == 0) GS_GIT(root, "remote", "add", "origin", "https://user:secret@example.com/repo.git");
    if (gtk_side_pick(3) == 0) GS_GIT(root, "remote", "add", "fork", "git@example.org:me/repo.git");
    if (gtk_side_pick(4) == 0) GS_GIT(root, "config", "remote.origin.pushurl", "ssh://example.com/push.git");
    gint commits = gtk_side_pick(6) == 0 ? 0 : 1 + gtk_side_pick(gtk_side_pick(4) == 0 ? 40 : 8);
    for (gint i = 0; i < commits; i++) {
        gint n = 1 + gtk_side_pick(3);
        for (gint j = 0; j < n; j++) {
            const gchar* f = GS_FILES[gtk_side_pick(G_N_ELEMENTS(GS_FILES))];
            gs_write(root, f);
            GS_GIT(root, "add", "--", f);
        }
        gchar* msg = g_strdup_printf("Commit %d: change %s%s", i, GS_FILES[gtk_side_pick(G_N_ELEMENTS(GS_FILES))],
                                     gtk_side_pick(3) == 0 ? "\n\nA body\nof two lines" : "");
        GS_GIT(root, "commit", "-q", "--allow-empty", "-m", msg);
        g_free(msg);
        switch (gtk_side_pick(10)) {
        case 0: {
            gchar* t = g_strdup_printf("v0.%d", i);
            GS_GIT(root, "tag", t);
            g_free(t);
            break;
        }
        case 1: {
            gchar* t = g_strdup_printf("v1.%d", i);
            GS_GIT(root, "tag", "-a", t, "-m", "Release notes\nwith details");
            g_free(t);
            break;
        }
        case 2: {
            gchar* b = g_strdup_printf("topic%d", i);
            GS_GIT(root, "branch", b);
            g_free(b);
            break;
        }
        case 3: { /* a side branch merged back */
            GS_GIT(root, "checkout", "-q", "-b", "side");
            gs_write(root, "side.txt");
            GS_GIT(root, "add", "side.txt");
            GS_GIT(root, "commit", "-q", "-m", "On the side");
            GS_GIT(root, "checkout", "-q", "main");
            gs_write(root, "main-only.txt");
            GS_GIT(root, "add", "main-only.txt");
            GS_GIT(root, "commit", "-q", "-m", "On main");
            GS_GIT(root, "merge", "-q", "--no-ff", "-m", "Merge side", "side");
            GS_GIT(root, "branch", "-D", "side");
            break;
        }
        default: break;
        }
    }
    if (commits > 0) {
        gint stashes = gtk_side_pick(3) == 0 ? 1 + gtk_side_pick(3) : 0;
        for (gint i = 0; i < stashes; i++) {
            gs_write(root, GS_FILES[gtk_side_pick(G_N_ELEMENTS(GS_FILES))]);
            if (gtk_side_pick(2) == 0) gs_write(root, "untracked-stash.txt");
            GS_GIT(root, "stash", "push", "-q", gtk_side_pick(2) ? "-u" : "-q", "-m", "Work in progress");
        }
        if (gtk_side_pick(4) == 0) GS_GIT(root, "branch", "--set-upstream-to=origin/main");
    }
    /* Changes left in the work tree */
    gint changes = gtk_side_pick(4) == 0 ? 0 : gtk_side_pick(8);
    for (gint i = 0; i < changes; i++) {
        const gchar* f = GS_FILES[gtk_side_pick(G_N_ELEMENTS(GS_FILES))];
        switch (gtk_side_pick(6)) {
        case 0: GS_GIT(root, "rm", "-q", "--cached", "--ignore-unmatch", "--", f); break;
        case 1: {
            gchar* path = g_build_filename(root, f, NULL);
            g_unlink(path);
            g_free(path);
            break;
        }
        case 2: gs_write(root, f); GS_GIT(root, "add", "--", f); break;
        case 3: {
            gchar* to = g_strdup_printf("moved/%d.txt", i);
            gchar* dir = g_build_filename(root, "moved", NULL);
            g_mkdir_with_parents(dir, 0755);
            GS_GIT(root, "mv", "-k", f, to);
            g_free(dir);
            g_free(to);
            break;
        }
        case 4: {
            gchar* u = g_strdup_printf("new/untracked%d.txt", i);
            gs_write(root, u);
            g_free(u);
            break;
        }
        default: gs_write(root, f); break;
        }
    }
    return root;
}

#endif /* GIT_SIDE_H */
