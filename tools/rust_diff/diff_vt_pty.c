/* Differential test: old C vt_pty (c_*, git show <port>~1) vs the Rust
 * port (POSIX side). usage: run <rounds> <seed> <work dir>: each round
 * runs one random case with the C pty, then with the Rust pty, and
 * compares everything the program wrote to the terminal (all callbacks
 * joined: their cuts vary), how it ended and the errors: output and exit
 * codes; the terminal size (sizes out of range) before and after a resize;
 * TERM, COLORTERM, an environment given or not, a folder given, missing or
 * not, the terminal being the controlling one; what is typed in canonical
 * mode (echoed) and a lot typed in raw mode (in pieces, more than the pty
 * takes at once: written when it is writable again) checked by cksum; the
 * program looked up in PATH or not, with a slash, missing; the pty freed
 * while the program runs (hung up); no pid wanted; NULL ptys. */
#include "terminal/vt_pty.h"

#include <glib/gstdio.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/wait.h>

VtPty* c_vt_pty_spawn(gchar** argv, const gchar* cwd, gchar** envv, gboolean search_path, gint cols, gint rows,
                      VtPtyOutputFunc output, gpointer user_data, GPid* pid, GError** error);
void c_vt_pty_write(VtPty* pty, const gchar* data, gsize len);
void c_vt_pty_resize(VtPty* pty, gint cols, gint rows);
void c_vt_pty_free(VtPty* pty);

typedef struct {
    gboolean rust;
    GString* out;
    gboolean exited;
    gint status;
    gint64 last_output;
} Run;

static gint failures;
static glong compared, timeouts;

static void same(const gchar* what, const gchar* ctx, gchar* c, gchar* r) {
    compared++;
    if (g_strcmp0(c, r) != 0 && failures++ < 5) {
        printf("DIFF %s %s\n  C:    %.1200s\n  Rust: %.1200s\n", what, ctx ? ctx : "-", c ? c : "(null)", r ? r : "(null)");
    }
    g_free(c);
    g_free(r);
}

static void on_output(const gchar* data, gsize len, gpointer user_data) {
    Run* run = user_data;
    g_string_append_len(run->out, data, (gssize)len);
    run->last_output = g_get_monotonic_time();
}

static void on_exit_cb(GPid pid, gint status, gpointer data) {
    Run* run = data;
    run->exited = TRUE;
    run->status = status;
    g_spawn_close_pid(pid);
}

/* Iterate until cond (a substring of the output, NULL: the program ended
 * and nothing came for 40 ms) or 3 s */
static gboolean wait_for(Run* run, const gchar* text) {
    gint64 end = g_get_monotonic_time() + 3 * G_USEC_PER_SEC;
    while (g_get_monotonic_time() < end) {
        if (text != NULL && strstr(run->out->str, text) != NULL) return TRUE;
        if (text == NULL && run->exited && g_get_monotonic_time() - run->last_output > 40000) return TRUE;
        g_main_context_iteration(NULL, FALSE);
        g_usleep(500);
    }
    return FALSE;
}

#define CALL(r, f, ...) ((r)->rust ? f(__VA_ARGS__) : c_##f(__VA_ARGS__))

static gchar* run_case(gboolean rust, guint32 seed, const gchar* work, gint* timed_out) {
    GRand* rnd = g_rand_new_with_seed(seed);
    Run run = {rust, g_string_new(NULL), FALSE, 0, g_get_monotonic_time()};
    GString* log = g_string_new(NULL);
    static const gint SIZES[][2] = {{80, 24}, {0, 0}, {-5, 3}, {70000, 70000}, {1, 1}, {65535, 2}, {132, 50}};
    const gint* size = SIZES[g_rand_int_range(rnd, 0, G_N_ELEMENTS(SIZES))];
    gint kind = g_rand_int_range(rnd, 0, 7);
    gchar* sh_argv[] = {(gchar*)"/bin/sh", (gchar*)"-c", NULL, NULL};
    gchar** argv = sh_argv;
    gchar* script = NULL;
    const gchar* cwd = NULL;
    gchar** envv = NULL;
    gboolean search = g_rand_boolean(rnd);
    gboolean want_pid = TRUE;
    const gchar* marker = "@@end";
    gsize raw_len = 0;
    switch (kind) {
    case 0: /* output and exit code */
        script = g_strdup_printf("printf 'hello\\n'; printf 'caf\\303\\251 \\033[1mno newline'; exit %d",
                                 g_rand_int_range(rnd, 0, 4));
        want_pid = g_rand_int_range(rnd, 0, 4) != 0;
        marker = want_pid ? NULL : "no newline"; /* without a pid, no end to wait for */
        break;
    case 1: /* sizes, resize, canonical input */
        script = g_strdup("stty size; read x; stty size; echo \"got:$x\"; echo @@end");
        break;
    case 2: { /* environment, folder, terminal */
        script = g_strdup("echo \"T=$TERM C=$COLORTERM F=${FAKE-unset}\"; pwd; test -t 0 && echo tty; "
                          "tty >/dev/null && echo ok; (: </dev/tty) 2>/dev/null && echo ctty; echo @@end");
        static const gchar* const CWDS[] = {NULL, "/", "/no/such/folder", NULL};
        gint c = g_rand_int_range(rnd, 0, 4);
        cwd = c == 3 ? work : CWDS[c];
        if (g_rand_boolean(rnd)) {
            envv = g_new0(gchar*, 5);
            envv[0] = g_strdup("PATH=/usr/bin:/bin");
            envv[1] = g_strdup("FAKE=caf\xc3\xa9 x");
            envv[2] = g_strdup("TERM=dumb");
            envv[3] = g_strdup("LC_ALL=C");
        }
        break;
    }
    case 3: /* a lot typed in raw mode */
        raw_len = (gsize)g_rand_int_range(rnd, 1, 300000);
        script = g_strdup("stty raw -echo; echo ready; head -c $N | cksum; echo @@end");
        envv = g_get_environ();
        {
            gchar* n = g_strdup_printf("%zu", raw_len);
            envv = g_environ_setenv(envv, "N", n, TRUE);
            g_free(n);
        }
        break;
    case 4: { /* the program looked up, or not */
        static gchar* const PROGS[][3] = {{"sh", "-c", NULL}, {"/bin/sh", "-c", NULL}, {"no-such-program-xyz", NULL, NULL},
                                          {"no/such/program", NULL, NULL}, {"true", NULL, NULL}};
        gint p = g_rand_int_range(rnd, 0, 5);
        argv = g_new0(gchar*, 4);
        for (gint i = 0; i < 2 && PROGS[p][i] != NULL; i++) argv[i] = PROGS[p][i];
        if (argv[1] != NULL) argv[2] = (gchar*)"echo looked up; exit 5";
        marker = NULL;
        break;
    }
    default: /* freed while it runs */
        script = g_strdup("trap '' INT; echo started; sleep 5; echo never");
        marker = "started";
        break;
    }
    if (script != NULL) sh_argv[2] = script;
    GError* error = NULL;
    GPid pid = 0;
    VtPty* pty = CALL(&run, vt_pty_spawn, argv, cwd, envv, search, size[0], size[1], on_output, &run, want_pid ? &pid : NULL, &error);
    g_string_append_printf(log, "kind %d spawn %s error %s %d [%s]\n", kind, pty ? "ok" : "NULL",
                           error ? g_quark_to_string(error->domain) : "-", error ? error->code : -1,
                           error ? error->message : "-");
    g_clear_error(&error);
    if (pty != NULL) {
        if (want_pid) g_child_watch_add(pid, on_exit_cb, &run);
        gboolean ok = TRUE;
        if (kind == 1) {
            ok = wait_for(&run, "\n");
            const gint* to = SIZES[g_rand_int_range(rnd, 0, G_N_ELEMENTS(SIZES))];
            gint cols = g_rand_boolean(rnd) ? to[0] : g_rand_int_range(rnd, -3, 300);
            gint rows = g_rand_boolean(rnd) ? to[1] : g_rand_int_range(rnd, -3, 100);
            CALL(&run, vt_pty_resize, pty, cols, rows);
            CALL(&run, vt_pty_write, pty, "go caf\xc3\xa9\n", 0); /* nothing */
            CALL(&run, vt_pty_write, pty, "go caf\xc3\xa9\n", 10);
        } else if (kind == 3) {
            ok = wait_for(&run, "ready");
            gchar* data = g_malloc(raw_len);
            for (gsize i = 0; i < raw_len; i++) data[i] = (gchar)g_rand_int_range(rnd, 0, 256);
            for (gsize at = 0; at < raw_len;) {
                gsize n = MIN(raw_len - at, (gsize)g_rand_int_range(rnd, 1, 70000));
                CALL(&run, vt_pty_write, pty, data + at, n);
                at += n;
            }
            g_free(data);
        }
        if (ok) ok = wait_for(&run, marker);
        if (!ok) {
            (*timed_out)++;
            g_string_append(log, "TIMEOUT\n");
        }
        if (kind >= 5 || marker == NULL || !want_pid) {
            CALL(&run, vt_pty_free, pty);
            pty = NULL;
        }
        if (want_pid) {
            gint64 end = g_get_monotonic_time() + 3 * G_USEC_PER_SEC;
            while (!run.exited && g_get_monotonic_time() < end) g_main_context_iteration(NULL, TRUE);
            if (WIFEXITED(run.status)) g_string_append_printf(log, "exit %d\n", WEXITSTATUS(run.status));
            else if (WIFSIGNALED(run.status)) g_string_append_printf(log, "signal %d\n", WTERMSIG(run.status));
            else g_string_append_printf(log, "status %d exited %d\n", run.status, run.exited);
        }
        if (pty != NULL) CALL(&run, vt_pty_free, pty);
        /* no output after the free */
        gsize len = run.out->len;
        for (gint i = 0; i < 20; i++) g_main_context_iteration(NULL, FALSE);
        if (run.out->len != len) g_string_append(log, "OUTPUT AFTER FREE\n");
    }
    g_string_append_printf(log, "output [%s]\n", run.out->str);
    g_string_free(run.out, TRUE);
    g_strfreev(envv);
    if (argv != sh_argv) g_free(argv);
    g_free(script);
    g_rand_free(rnd);
    return g_string_free(log, FALSE);
}

int main(int argc, char** argv) {
    if (argc < 4) {
        fprintf(stderr, "usage: %s <rounds> <seed> <work dir>\n", argv[0]);
        return 2;
    }
    gint rounds = atoi(argv[1]);
    guint32 seed = (guint32)atoi(argv[2]);
    const gchar* work = argv[3];
    g_mkdir_with_parents(work, 0755);

    c_vt_pty_write(NULL, "x", 1);
    vt_pty_write(NULL, "x", 1);
    c_vt_pty_resize(NULL, 3, 3);
    vt_pty_resize(NULL, 3, 3);
    c_vt_pty_free(NULL);
    vt_pty_free(NULL);
    gint tc = 0, tr = 0;
    for (gint round = 0; round < rounds; round++) {
        guint32 s = seed * 100003u + (guint32)round;
        gchar* ctx = g_strdup_printf("round %d", round);
        gchar* log_c = run_case(FALSE, s, work, &tc);
        gchar* log_r = run_case(TRUE, s, work, &tr);
        if (g_getenv("PTY_DIFF_SHOW")) printf("round %d\n%s\n", round, log_c);
        same("case", ctx, log_c, log_r);
        g_free(ctx);
    }
    timeouts = tc + tr;
    printf("%d rounds, %ld timeouts, %ld comparisons, %d differences\n", rounds, timeouts, compared, failures + (gint)timeouts);
    return failures != 0 || timeouts != 0;
}
