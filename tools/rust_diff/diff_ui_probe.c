/* Differential test of ui_probe (tools/rust_difftest.sh src/core/ui_probe.c):
 * the old C (c_ui_probe_*) and the Rust (ui_probe_*) are installed in the
 * same process, each on a file of its own (each keeps its path for the
 * process: a round runs in a child), so that one SIGUSR2 reaches both. A
 * round: the first install (a path, NULL, "", through LOOKIN_UI_PROBE set,
 * empty or unset), a second install (ignored once one took), then random
 * steps: 0 to 3 signals, busy idle work at higher priority, the main loop
 * run a little or until it is quiet; after each step the two files (and
 * the second paths) are compared.
 *
 * usage: tools/rust_difftest.sh src/core/ui_probe.c <old> tools/rust_diff/diff_ui_probe.c <rounds> <seed> */
#include "core/ui_probe.h"

#include <glib/gstdio.h>
#include <signal.h>
#include <stdlib.h>
#include <string.h>
#include <sys/wait.h>
#include <unistd.h>

void c_ui_probe_install(void);
void c_ui_probe_install_file(const gchar* path);

static GRand* rnd;

static gint pick(gint n) {
    return g_rand_int_range(rnd, 0, n);
}

static gchar* read_file(const gchar* path) {
    gchar* text = NULL;
    if (!g_file_get_contents(path, &text, NULL, NULL)) return g_strdup("(none)");
    gchar* e = g_strescape(text, NULL);
    g_free(text);
    return e;
}

static gboolean on_busy(gpointer data) {
    gint* left = data;
    return --*left > 0 ? G_SOURCE_CONTINUE : G_SOURCE_REMOVE;
}

/* side 0: C, 1: Rust. how: 0 path, 1 NULL, 2 "", 3 env set, 4 env empty, 5 env unset */
static void install(int side, int how, const gchar* path) {
    void (*file)(const gchar*) = side == 0 ? c_ui_probe_install_file : ui_probe_install_file;
    void (*env)(void) = side == 0 ? c_ui_probe_install : ui_probe_install;
    switch (how) {
    case 0: file(path); break;
    case 1: file(NULL); break;
    case 2: file(""); break;
    case 3: g_setenv("LOOKIN_UI_PROBE", path, TRUE); env(); break;
    case 4: g_setenv("LOOKIN_UI_PROBE", "", TRUE); env(); break;
    default: g_unsetenv("LOOKIN_UI_PROBE"); env(); break;
    }
}

static void quiet(void) {
    for (int i = 0; i < 20; i++) {
        while (g_main_context_iteration(NULL, FALSE)) {}
        g_usleep(500);
    }
}

/* One round in a child: 0 when the two sides agreed */
static int round_child(const gchar* dir, gboolean verbose, guint round) {
    gchar* paths[2][2];
    for (int side = 0; side < 2; side++)
        for (int k = 0; k < 2; k++) paths[side][k] = g_strdup_printf("%s/%c%d", dir, side ? 'r' : 'c', k);
    int how1 = pick(6), how2 = pick(6);
    for (int side = 0; side < 2; side++) install(side, how1, paths[side][0]);
    for (int side = 0; side < 2; side++) install(side, how2, paths[side][1]);
    GString* log = g_string_new(NULL);
    int differ = 0;
    gint steps = 1 + pick(8);
    for (gint step = 0; step <= steps; step++) {
        if (step < steps) {
            for (gint n = pick(4); n > 0; n--) raise(SIGUSR2);
            if (pick(2)) {
                gint* left = g_new(gint, 1);
                *left = 1 + pick(4);
                g_idle_add_full(pick(2) ? G_PRIORITY_DEFAULT_IDLE : G_PRIORITY_DEFAULT, on_busy, left, g_free);
            }
            switch (pick(3)) {
            case 0: break;
            case 1: for (gint n = pick(3); n > 0; n--) g_main_context_iteration(NULL, FALSE); break;
            default: quiet(); break;
            }
        } else {
            quiet();
        }
        g_string_append_printf(log, " %d:", step);
        for (int k = 0; k < 2; k++) {
            gchar* a = read_file(paths[0][k]);
            gchar* b = read_file(paths[1][k]);
            g_string_append_printf(log, " %s", a);
            if (strcmp(a, b) != 0) {
                differ = 1;
                g_print("DIFF round %u (install %d then %d) step %d file %d: C %s, Rust %s\n", round, how1, how2, step,
                        k, a, b);
            }
            g_free(a);
            g_free(b);
        }
    }
    if (verbose) g_print("%u: install %d %d%s\n", round, how1, how2, log->str);
    g_string_free(log, TRUE);
    for (int side = 0; side < 2; side++)
        for (int k = 0; k < 2; k++) {
            g_unlink(paths[side][k]);
            g_free(paths[side][k]);
        }
    return differ;
}

int main(int argc, char** argv) {
    if (argc < 3) {
        g_printerr("usage: run <rounds> <seed>\n");
        return 2;
    }
    guint rounds = (guint)atoi(argv[1]);
    guint seed = (guint)atoi(argv[2]);
    gboolean verbose = g_getenv("DIFF_VERBOSE") != NULL;
    gchar* dir = g_dir_make_tmp("diff_ui_probe_XXXXXX", NULL);
    guint differences = 0;
    for (guint round = 0; round < rounds; round++) {
        fflush(stdout);
        pid_t pid = fork();
        if (pid == 0) {
            rnd = g_rand_new_with_seed(seed * 100003u + round);
            signal(SIGUSR2, SIG_IGN); /* no probe installed: the signal must not kill the child */
            _exit(round_child(dir, verbose, round));
        }
        int status = 0;
        waitpid(pid, &status, 0);
        if (!WIFEXITED(status) || WEXITSTATUS(status) != 0) {
            differences++;
            if (!WIFEXITED(status)) g_print("DIFF round %u: the child died (status %d)\n", round, status);
        }
    }
    g_rmdir(dir);
    g_free(dir);
    g_print("%u rounds, %u comparisons, %u differences\n", rounds, rounds, differences);
    return differences == 0 ? 0 : 1;
}
