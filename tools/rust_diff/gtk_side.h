/* The frame of a differential test of a widget module (stage 3,
 * docs/rust-port-status.md), shared by tools/rust_diff/diff_<module>.c.
 *
 * The old C (c_*) and the Rust each run in a process and an X server of
 * their own (xvfb-run, the same seed), both at once: keyboard focus goes
 * to the active window only, a module's global state and GObject types are
 * the process's. Each side writes records "label\001state\002"; the parent
 * compares them in order. GTK's caches, settings and data (XDG_*) and HOME
 * are folders of the run, empty at its start, so that nothing of the user's
 * (an org.lang, a settings.ini) changes what either side sees.
 *
 * A harness defines its side, then hands it to gtk_side_main():
 *
 *     static void run(guint rounds) { for (...) { ...; gtk_side_record(...); } }
 *     int main(int argc, char** argv) { return gtk_side_main(argc, argv, "panels", run); }
 *
 * In the side: gtk_side_me (0 the old C, 1 the Rust), gtk_side_pick(),
 * GTK_SIDE_SOME(list), gtk_side_settle() (by condition once the harness
 * gives its state: gtk_side_set_state()), gtk_side_wait(), gtk_side_logged() (the messages
 * logged or printed since the last record), gtk_side_watch_popover(),
 * gtk_side_xdotool() (pointer and keys through XTest).
 *
 * usage: run <rounds> <seed>. DIFF_SHOW set: each record printed by the
 * side. DIFF_SERIAL set: one side after the other (to tell a timing flake
 * from a real difference: a difference seen with both at once is run again
 * this way before it counts; DIFF_NO_RERUN set: not run again, for
 * mutants). DIFF_SIDE=0 or 1: that side alone, in this
 * process (with a display, a debugger can run it), its records written to
 * DIFF_OUT. */
#ifndef GTK_SIDE_H
#define GTK_SIDE_H

#include "widget_dump.h"

#include <gdk/x11/gdkx.h>
#include <glib/gstdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/wait.h>

static gint gtk_side_me;
static GRand* gtk_side_rnd;
static GString* gtk_side_log;
static FILE* gtk_side_out;
/* The run's folder (HOME and XDG_* are under it) */
static const gchar* gtk_side_dir;

static inline gint gtk_side_pick(gint n) {
    return g_rand_int_range(gtk_side_rnd, 0, n);
}

static inline const gchar* gtk_side_some(const gchar* const* list, gint n) {
    return list[gtk_side_pick(n)];
}
#define GTK_SIDE_SOME(list) gtk_side_some(list, G_N_ELEMENTS(list))

/* A message with its addresses ("0x55d0c3a1e2b0", not the same in two
 * processes) as "0x?" */
static inline gchar* gtk_side_no_addresses(const gchar* text) {
    static GRegex* address;
    if (address == NULL) address = g_regex_new("0x[0-9a-fA-F]+", 0, 0, NULL);
    return g_regex_replace_literal(address, text, -1, 0, "0x?", 0, NULL);
}

static inline GLogWriterOutput gtk_side_writer(GLogLevelFlags level, const GLogField* fields, gsize n, gpointer data) {
    (void)data;
    for (gsize i = 0; i < n; i++) {
        if (g_strcmp0(fields[i].key, "MESSAGE") == 0) {
            gchar* text = gtk_side_no_addresses(fields[i].value);
            g_string_append_printf(gtk_side_log, "[log %d %s]", level & G_LOG_LEVEL_MASK, text);
            g_free(text);
        }
    }
    return G_LOG_WRITER_HANDLED;
}

static inline void gtk_side_printerr(const gchar* text) {
    gchar* plain = gtk_side_no_addresses(text);
    g_string_append_printf(gtk_side_log, "[printerr %s]", plain);
    g_free(plain);
}

/* The messages logged or printed since the last record */
static inline const gchar* gtk_side_logged(void) {
    return gtk_side_log->str;
}

/* One record: label (the step, the round) and the state to compare, with
 * the messages logged since the last one */
static inline void gtk_side_record(const gchar* label, const gchar* state) {
    if (g_getenv("DIFF_SHOW") != NULL) g_print("%s: %s logged %s\n", label, state, gtk_side_log->str);
    fprintf(gtk_side_out, "%s\001%s logged %s\002", label, state, gtk_side_log->str);
    fflush(gtk_side_out);
    g_string_truncate(gtk_side_log, 0);
}

/* The state a harness compares, for the waits by condition (NULL: fixed
 * waits only) */
typedef gchar* (*GtkSideStateFunc)(gpointer data);
static GtkSideStateFunc gtk_side_state_func;
static gpointer gtk_side_state_data;
static gint64 gtk_side_settle_us, gtk_side_settle_calls, gtk_side_settle_capped;
/* Set by gtk_side_xdotool(): XTest events come from another X client, which
 * gdk_display_sync() does not wait for; the next wait is then the fixed one
 * (a state still for 3 frames was seen before a motion's effect came) */
static gboolean gtk_side_x_input;

static inline void gtk_side_set_state(GtkSideStateFunc func, gpointer data) {
    gtk_side_state_func = func;
    gtk_side_state_data = data;
}

/* The main loop run for ms milliseconds after the X server's answers (a
 * frame clock keeps the loop busy: no quiet moment to wait for), then two
 * frames of win (NULL: none). For what the state does not show: a timer of
 * the module, the window's own changes. */
static inline void gtk_side_wait(GtkWidget* win, gint ms) {
    gdk_display_sync(gdk_display_get_default());
    gint64 end = g_get_monotonic_time() + (gint64)ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
    if (win != NULL) widget_dump_frames(win, 2);
    for (gint i = 0; i < 5; i++) g_main_context_iteration(NULL, FALSE);
}

/* Wait until what the harness compares is still (gtk_side_set_state()):
 * the X server's answers received and what is ready run, then the state
 * the same GTK_SIDE_STABLE times in a row (3), a frame apart; at least
 * GTK_SIDE_MIN_US (15 ms: a result from a thread must have come), at most
 * ms. Without a state function, after gtk_side_xdotool(), or with
 * GTK_SIDE_SETTLE=fixed, the fixed wait.
 * About 4 times faster than the fixed wait, mutants caught the same
 * (path_suggest, panels). A timer of the module outlives it: gtk_side_wait()
 * for those. */
static inline void gtk_side_settle_for(GtkWidget* win, gint ms) {
    gint64 t0 = g_get_monotonic_time();
    gtk_side_settle_calls++;
    gboolean x_input = gtk_side_x_input;
    gtk_side_x_input = FALSE;
    if (gtk_side_state_func == NULL || win == NULL || x_input || g_strcmp0(g_getenv("GTK_SIDE_SETTLE"), "fixed") == 0) {
        gtk_side_wait(win, ms);
        gtk_side_settle_us += g_get_monotonic_time() - t0;
        return;
    }
    const gint64 min_us = MIN(g_getenv("GTK_SIDE_MIN_US") ? atoi(g_getenv("GTK_SIDE_MIN_US")) : 15000, (gint64)ms * 1000);
    const gint stable = g_getenv("GTK_SIDE_STABLE") ? atoi(g_getenv("GTK_SIDE_STABLE")) : 3;
    gint64 cap = t0 + (gint64)ms * 1000;
    gchar* last = NULL;
    gint same = 0;
    for (;;) {
        gdk_display_sync(gdk_display_get_default());
        for (gint i = 0; i < 200 && g_main_context_iteration(NULL, FALSE); i++) {
        }
        /* The messages logged while looking are the step's: kept */
        gchar* now = gtk_side_state_func(gtk_side_state_data);
        same = last != NULL && strcmp(now, last) == 0 ? same + 1 : 0;
        g_free(last);
        last = now;
        gint64 t = g_get_monotonic_time();
        if (same >= stable && t - t0 >= min_us) break;
        if (t >= cap) {
            gtk_side_settle_capped++;
            break;
        }
        widget_dump_frames(win, 1);
    }
    g_free(last);
    for (gint i = 0; i < 5; i++) g_main_context_iteration(NULL, FALSE);
    gtk_side_settle_us += g_get_monotonic_time() - t0;
}

static inline void gtk_side_settle(GtkWidget* win) {
    gtk_side_settle_for(win, 120);
}

static inline gboolean gtk_side_reshow(gpointer data) {
    if (gtk_widget_get_parent(data) != NULL) gtk_popover_popup(data);
    g_object_unref(data);
    return G_SOURCE_REMOVE;
}

/* A popover hidden by GTK, not by the module: its surface unmapped by the
 * X server while it was shown (an unmapping that came back after it was
 * shown again; at random, in both sides alike). GTK hides it from the
 * surface's "notify::mapped", so an emission on the surface is under way;
 * a module's own popdown unmaps it before telling. Shown again. */
static inline void gtk_side_on_popover_visible(GObject* object, GParamSpec* pspec, gpointer data) {
    (void)pspec;
    (void)data;
    GtkWidget* popover = GTK_WIDGET(object);
    if (gtk_widget_get_visible(popover)) return;
    GdkSurface* surface = gtk_native_get_surface(GTK_NATIVE(popover));
    if (surface != NULL && g_signal_get_invocation_hint(surface) != NULL) {
        if (g_getenv("DIFF_SHOW") != NULL) g_printerr("popover hidden by GTK: shown again\n");
        g_idle_add(gtk_side_reshow, g_object_ref(popover));
    }
}

static inline void gtk_side_watch_popover(GtkWidget* popover) {
    g_signal_connect(popover, "notify::visible", G_CALLBACK(gtk_side_on_popover_visible), NULL);
}

/* xdotool with args (NULL-terminated), on the side's X server; the window
 * of widget, when given, as "%w" in args (its X id). TRUE when it ran. */
static inline gboolean gtk_side_xdotool(GtkWidget* widget, const gchar* const* args) {
    gtk_side_x_input = TRUE;
    GPtrArray* argv = g_ptr_array_new_with_free_func(g_free);
    g_ptr_array_add(argv, g_strdup("xdotool"));
    gchar* xid = NULL;
    if (widget != NULL) {
        GdkSurface* surface = gtk_native_get_surface(gtk_widget_get_native(widget));
        xid = g_strdup_printf("%lu", (gulong)gdk_x11_surface_get_xid(surface));
    }
    for (gint i = 0; args[i] != NULL; i++) {
        g_ptr_array_add(argv, g_strdup(strcmp(args[i], "%w") == 0 && xid != NULL ? xid : args[i]));
    }
    g_ptr_array_add(argv, NULL);
    gint status = 0;
    gboolean ok = g_spawn_sync(NULL, (gchar**)argv->pdata, NULL, G_SPAWN_SEARCH_PATH | G_SPAWN_STDOUT_TO_DEV_NULL,
                               NULL, NULL, NULL, NULL, &status, NULL) &&
                  g_spawn_check_wait_status(status, NULL);
    g_ptr_array_unref(argv);
    g_free(xid);
    return ok;
}

/* The point (x, y) of widget in its window (the X window's coordinates) */
static inline gboolean gtk_side_window_point(GtkWidget* widget, gdouble x, gdouble y, gint* wx, gint* wy) {
    GtkNative* native = gtk_widget_get_native(widget);
    graphene_point_t in = GRAPHENE_POINT_INIT((float)x, (float)y), at;
    if (native == NULL || !gtk_widget_compute_point(widget, GTK_WIDGET(native), &in, &at)) return FALSE;
    gdouble sx = 0, sy = 0;
    gtk_native_get_surface_transform(native, &sx, &sy);
    *wx = (gint)(at.x + sx);
    *wy = (gint)(at.y + sy);
    return TRUE;
}

static guint64 gtk_side_checks, gtk_side_differences;

static inline void gtk_side_same(const gchar* what, guint i, const gchar* c, const gchar* r) {
    gtk_side_checks++;
    if (g_strcmp0(c, r) != 0) {
        gtk_side_differences++;
        if (gtk_side_differences < 6) {
            /* Around the first character that differs */
            gsize at = 0;
            while (c != NULL && r != NULL && c[at] != '\0' && c[at] == r[at]) at++;
            gsize from = at > 300 ? at - 300 : 0;
            gchar* ex[2];
            const gchar* both[2] = {c, r};
            for (gint k = 0; k < 2; k++) { /* on one line */
                ex[k] = g_strndup(both[k] != NULL && strlen(both[k]) >= from ? both[k] + from : "(none)", 900);
                g_strdelimit(ex[k], "\n", '|');
            }
            g_print("DIFF %s record %u, at %" G_GSIZE_FORMAT "\n  C:    ...%s\n  Rust: ...%s\n", what, i, at, ex[0], ex[1]);
            g_free(ex[0]);
            g_free(ex[1]);
        }
    }
}

static inline void gtk_side_remove_tree(const gchar* path) {
    gchar* cmd = g_strdup_printf("rm -rf '%s'", path);
    if (system(cmd) != 0) g_printerr("%s not removed\n", path);
    g_free(cmd);
}

/* Both sides run (at once unless DIFF_SERIAL), their records compared:
 * the number of differences */
static inline guint64 gtk_side_compare(gchar** argv, const gchar* dir, gboolean serial) {
    gchar* paths[2];
    GPid pids[2] = {0, 0};
    for (gint k = 0; k < 2; k++) {
        paths[k] = g_strdup_printf("%s/side%d", dir, k);
        gchar* side = g_strdup_printf("%d", k);
        gchar** env = g_get_environ();
        env = g_environ_setenv(env, "DIFF_SIDE", side, TRUE);
        env = g_environ_setenv(env, "DIFF_OUT", paths[k], TRUE);
        gchar* args[] = {"xvfb-run", "-a", argv[0], argv[1], argv[2], NULL};
        GError* error = NULL;
        if (!g_spawn_async(NULL, args, env, G_SPAWN_SEARCH_PATH | G_SPAWN_DO_NOT_REAP_CHILD | G_SPAWN_CHILD_INHERITS_STDIN,
                           NULL, NULL, &pids[k], &error)) {
            g_print("side %d not run: %s\n", k, error->message);
            g_clear_error(&error);
        }
        g_strfreev(env);
        g_free(side);
        /* xvfb-run -a picks its display by trying: the second one started
         * at once could pick the same; a moment apart */
        if (serial || k == 0) {
            if (serial && pids[k] != 0) {
                gint status = 0;
                waitpid(pids[k], &status, 0);
                if (!g_spawn_check_wait_status(status, NULL)) g_print("side %d ended badly (status %d)\n", k, status);
                pids[k] = 0;
            } else {
                g_usleep(300000);
            }
        }
    }
    for (gint k = 0; k < 2; k++) {
        if (pids[k] == 0) continue;
        gint status = 0;
        waitpid(pids[k], &status, 0);
        if (!g_spawn_check_wait_status(status, NULL)) g_print("side %d ended badly (status %d)\n", k, status);
    }
    gchar* texts[2];
    for (gint k = 0; k < 2; k++) {
        texts[k] = NULL;
        g_file_get_contents(paths[k], &texts[k], NULL, NULL);
        if (texts[k] == NULL) texts[k] = g_strdup("");
        g_unlink(paths[k]);
        g_free(paths[k]);
    }
    guint64 before = gtk_side_differences;
    gchar** rec[2] = {g_strsplit(texts[0], "\002", -1), g_strsplit(texts[1], "\002", -1)};
    guint n0 = g_strv_length(rec[0]), n1 = g_strv_length(rec[1]);
    for (guint i = 0; i < MAX(n0, n1); i++) {
        const gchar* a = i < n0 ? rec[0][i] : "(missing)";
        const gchar* b = i < n1 ? rec[1][i] : "(missing)";
        const gchar* sep = strchr(a, 1);
        gchar* label = sep != NULL ? g_strndup(a, (gsize)(sep - a)) : g_strdup("record");
        gtk_side_same(label, i, a, b);
        g_free(label);
    }
    g_strfreev(rec[0]);
    g_strfreev(rec[1]);
    g_free(texts[0]);
    g_free(texts[1]);
    return gtk_side_differences - before;
}

/* Run a harness: one side in this process (DIFF_SIDE), else both sides and
 * their comparison. run(rounds) makes the side's steps and records. */
static inline int gtk_side_main(int argc, char** argv, const gchar* name, void (*run)(guint rounds)) {
    if (argc < 3) {
        g_printerr("usage: run <rounds> <seed>\n");
        return 2;
    }
    guint rounds = (guint)atoi(argv[1]);
    if (rounds == 0) return 0;
    if (g_getenv("DIFF_SIDE") != NULL) {
        gtk_side_me = atoi(g_getenv("DIFF_SIDE"));
        const gchar* to = g_getenv("DIFF_OUT");
        gtk_side_out = fopen(to != NULL ? to : "/dev/null", "w");
        gtk_side_dir = g_getenv("DIFF_DIR") != NULL ? g_getenv("DIFF_DIR") : g_get_tmp_dir();
        gtk_side_log = g_string_new(NULL);
        g_log_set_writer_func(gtk_side_writer, NULL, NULL);
        g_set_printerr_handler(gtk_side_printerr);
        if (!widget_dump_init()) {
            fprintf(stderr, "no display: run under xvfb-run\n");
            exit(2);
        }
        gtk_side_rnd = g_rand_new_with_seed((guint32)atoi(argv[2]));
        g_rand_int(gtk_side_rnd);
        run(rounds);
        fclose(gtk_side_out);
        if (g_getenv("DIFF_SETTLE_STATS") != NULL) {
            fprintf(stderr, "side %d: %" G_GINT64_FORMAT " waits, %.1f s, %" G_GINT64_FORMAT " at their cap\n",
                    gtk_side_me, gtk_side_settle_calls, gtk_side_settle_us / 1e6, gtk_side_settle_capped);
        }
        exit(0);
    }
    gchar* tmpl = g_strdup_printf("diff-%s-XXXXXX", name);
    gchar* dir = g_dir_make_tmp(tmpl, NULL);
    g_free(tmpl);
    g_setenv("DIFF_DIR", dir, TRUE);
    static const gchar* const XDG[] = {"XDG_CACHE_HOME", "XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_STATE_HOME", "HOME"};
    for (guint i = 0; i < G_N_ELEMENTS(XDG); i++) {
        gchar* sub = g_build_filename(dir, XDG[i], NULL);
        g_mkdir(sub, 0700);
        g_setenv(XDG[i], sub, TRUE);
        g_free(sub);
    }
    gboolean serial = g_getenv("DIFF_SERIAL") != NULL;
    guint64 found = gtk_side_compare(argv, dir, serial);
    if (found != 0 && !serial && g_getenv("DIFF_NO_RERUN") == NULL) {
        /* Both at once load the machine: run again one after the other, and
         * count that run's differences (a timing flake goes away) */
        g_print("%" G_GUINT64_FORMAT " differences with both sides at once: run again one side after the other\n",
                found);
        gtk_side_differences -= found;
        gtk_side_checks = 0;
        gtk_side_compare(argv, dir, TRUE);
    }
    g_print("%u rounds, %" G_GUINT64_FORMAT " checks, %" G_GUINT64_FORMAT " differences\n", rounds, gtk_side_checks,
            gtk_side_differences);
    gtk_side_remove_tree(dir);
    g_free(dir);
    return gtk_side_differences == 0 ? 0 : 1;
}

#endif /* GTK_SIDE_H */
