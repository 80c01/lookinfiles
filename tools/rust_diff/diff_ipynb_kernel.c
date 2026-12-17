/* Differential test: old C ipynb_kernel (c_*, git show <port>~1) vs the
 * Rust port. usage: run <rounds> <seed> <work dir>: each round runs one
 * session with the C kernel and one with the Rust kernel against
 * tools/rust_diff/fake_ipynb_bridge.py with the same seed (so the same
 * events): callbacks set or not, an environment given or not, kernel names
 * and folders with quotes and control characters; commands before the
 * first event and from the callbacks (execute, input, complete with
 * negative cursors, interrupt, restart); a sync cell (999999) until
 * nothing more was sent, then the kernel freed, or the bridge exiting
 * first (the "exited" failure with the end of its stderr). Compared: every
 * callback with its arguments, the state, and the commands the bridge
 * read (up to its exiting); a bridge exiting while the kernel is off
 * (nothing said). Then the kernel
 * list (the bridge with --list: kernels, errors, nothing, stderr), a
 * missing program, a cancelled list, and kernelspec JSON of random specs. */
#include "jupyter/ipynb_kernel.h"

#include <glib/gstdio.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

IpynbKernel* c_ipynb_kernel_new(const IpynbKernelCallbacks* callbacks, gpointer data);
void c_ipynb_kernel_free(IpynbKernel* kernel);
gboolean c_ipynb_kernel_start(IpynbKernel* kernel, const gchar* const* argv, const gchar* const* envp,
                              const gchar* kernel_name, const gchar* cwd, GError** error);
IpynbKernelState c_ipynb_kernel_get_state(const IpynbKernel* kernel);
void c_ipynb_kernel_execute(IpynbKernel* kernel, guint cell, const gchar* code);
void c_ipynb_kernel_input(IpynbKernel* kernel, const gchar* value);
void c_ipynb_kernel_complete(IpynbKernel* kernel, guint request, const gchar* code, gint cursor);
void c_ipynb_kernel_interrupt(IpynbKernel* kernel);
void c_ipynb_kernel_restart(IpynbKernel* kernel);
void c_ipynb_kernel_spec_free(IpynbKernelSpec* spec);
gchar* c_ipynb_kernel_spec_to_json(const IpynbKernelSpec* spec);
gchar* c_ipynb_kernel_spec_language_info(const IpynbKernelSpec* spec);
void c_ipynb_kernel_list(const gchar* const* argv, const gchar* const* envp, GCancellable* cancel,
                         IpynbKernelListFunc done, gpointer data);

#define SYNC_CELL 999999

typedef struct {
    gboolean rust;
    IpynbKernel* k;
    GString* log;
    GRand* rnd;
    gboolean sent, done, freeing;
} Session;

static gint failures;
static glong compared, callbacks, exits, timeouts;
static const gchar* script;

static void same(const gchar* what, const gchar* ctx, gchar* c, gchar* r) {
    compared++;
    if (g_strcmp0(c, r) != 0 && failures++ < 5) {
        gsize i = 0;
        while (c && r && c[i] != '\0' && c[i] == r[i]) i++;
        gsize from = i > 300 ? i - 300 : 0;
        printf("DIFF %s %s at %zu\n  C:    %.900s\n  Rust: %.900s\n", what, ctx ? ctx : "-", i, c ? c + from : "(null)",
               r ? r + from : "(null)");
    }
    g_free(c);
    g_free(r);
}

#define CALL(s, f, ...) ((s)->rust ? f(__VA_ARGS__) : c_##f(__VA_ARGS__))

static const gchar* show(const gchar* s) {
    return s != NULL ? s : "(null)";
}

static gboolean free_later(gpointer data) {
    Session* s = data;
    g_string_append_printf(s->log, "free in state %d\n", CALL(s, ipynb_kernel_get_state, s->k));
    if (s->rust) ipynb_kernel_free(s->k);
    else c_ipynb_kernel_free(s->k);
    s->k = NULL;
    s->done = TRUE;
    return G_SOURCE_REMOVE;
}

static void finish(Session* s) {
    if (s->freeing) return;
    s->freeing = TRUE;
    g_idle_add_full(G_PRIORITY_HIGH, free_later, s, NULL);
}

static void sync_cell(Session* s) {
    s->sent = FALSE;
    CALL(s, ipynb_kernel_execute, s->k, SYNC_CELL, "zz");
}

/* Some commands, sometimes */
static void act(Session* s, gint odds) {
    if (s->freeing || g_rand_int_range(s->rnd, 0, odds) != 0) return;
    static const gchar* const CODE[] = {"print(1)", "", "caf\xc3\xa9 \"q\" \\ \t\r\n\x01", "input()", NULL};
    s->sent = TRUE;
    switch (g_rand_int_range(s->rnd, 0, 6)) {
    case 0:
    case 1: CALL(s, ipynb_kernel_execute, s->k, (guint)g_rand_int_range(s->rnd, 0, 50), CODE[g_rand_int_range(s->rnd, 0, 5)]); break;
    case 2: CALL(s, ipynb_kernel_input, s->k, CODE[g_rand_int_range(s->rnd, 0, 5)]); break;
    case 3:
        CALL(s, ipynb_kernel_complete, s->k, (guint)g_rand_int(s->rnd), CODE[g_rand_int_range(s->rnd, 0, 5)],
             g_rand_int_range(s->rnd, -3, 20));
        break;
    case 4: CALL(s, ipynb_kernel_interrupt, s->k); break;
    default: CALL(s, ipynb_kernel_restart, s->k);
    }
}

static void cb_state(IpynbKernelState state, gpointer data) {
    Session* s = data;
    callbacks++;
    g_string_append_printf(s->log, "state %d (get %d)\n", state, CALL(s, ipynb_kernel_get_state, s->k));
    act(s, 3);
}

static void cb_started(const gchar* spec, const gchar* info, const gchar* display, const gchar* python, const gchar* env,
                       gpointer data) {
    Session* s = data;
    callbacks++;
    g_string_append_printf(s->log, "started [%s] [%s] [%s] [%s] [%s]\n", show(spec), show(info), show(display), show(python),
                           show(env));
    act(s, 2);
}

static void cb_failed(const gchar* code, const gchar* message, gpointer data) {
    Session* s = data;
    callbacks++;
    g_string_append_printf(s->log, "failed [%s] [%s] (state %d)\n", show(code), show(message),
                           CALL(s, ipynb_kernel_get_state, s->k));
    if (g_strcmp0(code, "exited") == 0) {
        exits++;
        if (g_rand_boolean(s->rnd)) CALL(s, ipynb_kernel_execute, s->k, 3, "after"); /* dropped */
        finish(s);
    } else {
        act(s, 2);
    }
}

static void cb_execute_input(guint cell, gint count, gpointer data) {
    Session* s = data;
    callbacks++;
    g_string_append_printf(s->log, "execute_input %u %d\n", cell, count);
}

static void cb_output(guint cell, const gchar* json, gpointer data) {
    Session* s = data;
    callbacks++;
    g_string_append_printf(s->log, "output %u [%s]\n", cell, show(json));
    act(s, 4);
}

static void cb_clear(guint cell, gboolean wait, gpointer data) {
    Session* s = data;
    callbacks++;
    g_string_append_printf(s->log, "clear %u %d\n", cell, wait);
}

static void cb_done(guint cell, const gchar* status, gpointer data) {
    Session* s = data;
    callbacks++;
    g_string_append_printf(s->log, "done %u [%s]\n", cell, show(status));
    if (cell == SYNC_CELL && g_strcmp0(status, "sync") == 0 && !s->freeing) {
        if (s->sent) {
            sync_cell(s);
        } else if (g_rand_int_range(s->rnd, 0, 3) == 0) {
            act(s, 1);
            sync_cell(s);
        } else {
            finish(s);
        }
    } else {
        act(s, 3);
    }
}

static void cb_input(const gchar* prompt, gboolean password, gpointer data) {
    Session* s = data;
    callbacks++;
    g_string_append_printf(s->log, "input_request [%s] %d\n", show(prompt), password);
    if (g_rand_boolean(s->rnd)) {
        s->sent = TRUE;
        CALL(s, ipynb_kernel_input, s->k, "answer\n\"x\"");
    }
}

static void cb_complete(guint request, const gchar* const* matches, const gchar* const* kinds, gint start, gint end,
                        gpointer data) {
    Session* s = data;
    callbacks++;
    g_string_append_printf(s->log, "complete %u %d %d:", request, start, end);
    for (guint i = 0; matches[i] != NULL; i++) g_string_append_printf(s->log, " [%s/%s]", matches[i], kinds[i]);
    guint nk = g_strv_length((gchar**)kinds);
    g_string_append_printf(s->log, " (%u kinds)\n", nk);
    act(s, 3);
}

/* Off and nothing for 300 ms: the bridge exited while the kernel was off
 * (no callback says so) */
static gboolean check_quiet(gpointer data) {
    Session* s = data;
    static gint ticks;
    if (s->k == NULL || s->freeing || CALL(s, ipynb_kernel_get_state, s->k) != IPYNB_KERNEL_OFF) {
        ticks = 0;
        return G_SOURCE_CONTINUE;
    }
    if (++ticks >= 6) {
        ticks = 0;
        g_string_append(s->log, "quiet\n");
        finish(s);
    }
    return G_SOURCE_CONTINUE;
}

static gboolean on_timeout(gpointer data) {
    *(gboolean*)data = TRUE;
    return G_SOURCE_REMOVE;
}

/* The bridge's log, cut at "exiting". Complete at the end of a session:
 * the kernel is freed once the bridge read everything up to the last sync
 * cell, or once it exited. (Freeing the kernel does not end the bridge's
 * stdin: the GSubprocess keeps the pipe until the bridge exits, in the C
 * too; the bridges end with this program.) */
static gchar* bridge_log(const gchar* path) {
    gchar* text = NULL;
    g_file_get_contents(path, &text, NULL, NULL);
    gchar* cut = text != NULL ? strstr(text, "\nexiting\n") : NULL;
    if (cut != NULL) cut[1] = '\0'; /* commands written after it may or may not be read */
    return text;
}

static gchar** fake_env(GRand* rnd) {
    if (g_rand_boolean(rnd)) return NULL;
    gchar** env = g_get_environ();
    return g_environ_setenv(env, "FAKE_ENV", "caf\xc3\xa9 x", TRUE);
}

static gchar* run_session(gboolean rust, guint32 seed, const gchar* work, gint round) {
    gchar* logpath = g_strdup_printf("%s/bridge-%d-%s.log", work, round, rust ? "rust" : "c");
    g_remove(logpath);
    gchar* seed_s = g_strdup_printf("%u", seed);
    const gchar* argv[] = {"python3", script, seed_s, logpath, NULL};
    Session s = {0};
    s.rust = rust;
    s.log = g_string_new(NULL);
    s.rnd = g_rand_new_with_seed(seed);
    IpynbKernelCallbacks cb = {cb_state, cb_started, cb_failed, cb_execute_input, cb_output, cb_clear, cb_done, cb_input, cb_complete};
    gpointer* slots = (gpointer*)&cb;
    for (guint i = 0; i < sizeof cb / sizeof(gpointer); i++) {
        /* done and failed are needed to end the session */
        if (i != 2 && i != 6 && g_rand_int_range(s.rnd, 0, 6) == 0) slots[i] = NULL;
    }
    s.k = CALL(&s, ipynb_kernel_new, &cb, &s);
    g_string_append_printf(s.log, "new: state %d\n", CALL(&s, ipynb_kernel_get_state, s.k));
    act(&s, 3); /* before the start: dropped */
    gchar** env = fake_env(s.rnd);
    static const gchar* const NAMES[] = {"python3", "", "with \"q\"\n", NULL};
    static const gchar* const CWDS[] = {"/home/u/proj", "caf\xc3\xa9\\dir", NULL};
    GError* error = NULL;
    gboolean ok = CALL(&s, ipynb_kernel_start, s.k, argv, (const gchar* const*)env, NAMES[g_rand_int_range(s.rnd, 0, 4)],
                       CWDS[g_rand_int_range(s.rnd, 0, 3)], &error);
    g_assert_no_error(error);
    g_string_append_printf(s.log, "start %d state %d\n", ok, CALL(&s, ipynb_kernel_get_state, s.k));
    if (g_rand_int_range(s.rnd, 0, 4) == 0) {
        ok = CALL(&s, ipynb_kernel_start, s.k, argv, NULL, "again", NULL, &error);
        g_string_append_printf(s.log, "start again %d\n", ok);
    }
    gint n = g_rand_int_range(s.rnd, 0, 4);
    for (gint i = 0; i < n; i++) act(&s, 1);
    sync_cell(&s);
    gboolean timed_out = FALSE;
    guint t = g_timeout_add(3000, on_timeout, &timed_out);
    guint quiet = g_timeout_add(50, check_quiet, &s);
    while (!s.done && !timed_out) g_main_context_iteration(NULL, TRUE);
    g_source_remove(quiet);
    if (timed_out) {
        g_string_append(s.log, "TIMEOUT\n");
        free_later(&s);
    } else {
        g_source_remove(t);
    }
    gchar* text = bridge_log(logpath);
    g_string_append_printf(s.log, "--- bridge read:\n%s", text ? text : "(no log)\n");
    g_free(text);
    if (!g_getenv("IPYNB_DIFF_KEEP")) g_remove(logpath);
    g_strfreev(env);
    g_rand_free(s.rnd);
    g_free(seed_s);
    g_free(logpath);
    return g_string_free(s.log, FALSE);
}

/* --- The kernel list --- */

typedef struct {
    GString* log;
    gboolean done;
} ListWait;

static void on_listed(GPtrArray* specs, const gchar* code, const gchar* message, gpointer data) {
    ListWait* w = data;
    g_string_append_printf(w->log, "listed code [%s] message [%s] specs", show(code), show(message));
    if (specs == NULL) {
        g_string_append(w->log, " NULL");
    } else {
        for (guint i = 0; i < specs->len; i++) {
            IpynbKernelSpec* sp = g_ptr_array_index(specs, i);
            g_string_append_printf(w->log, " {%s|%s|%s}", show(sp->name), show(sp->display_name), show(sp->language));
        }
        g_ptr_array_unref(specs);
    }
    g_string_append_c(w->log, '\n');
    w->done = TRUE;
}

static gchar* run_list(gboolean rust, guint32 seed, const gchar* work, gint round, gint how) {
    gchar* logpath = g_strdup_printf("%s/list-%d-%s.log", work, round, rust ? "rust" : "c");
    g_remove(logpath);
    gchar* seed_s = g_strdup_printf("%u", seed);
    const gchar* argv[] = {how == 1 || how == 3 ? "no-such-bridge-xyz" : "python3", script, seed_s, logpath, NULL};
    GRand* rnd = g_rand_new_with_seed(seed);
    gchar** env = fake_env(rnd);
    ListWait w = {g_string_new(NULL), FALSE};
    GCancellable* cancel = how >= 2 ? g_cancellable_new() : g_rand_boolean(rnd) ? g_cancellable_new() : NULL;
    if (how >= 2) g_cancellable_cancel(cancel);
    if (rust) ipynb_kernel_list(argv, (const gchar* const*)env, cancel, on_listed, &w);
    else c_ipynb_kernel_list(argv, (const gchar* const*)env, cancel, on_listed, &w);
    g_string_append_printf(w.log, "called: done %d\n", w.done);
    gboolean timed_out = FALSE;
    guint t = g_timeout_add(how >= 2 ? 300 : 3000, on_timeout, &timed_out);
    while (!w.done && !timed_out) g_main_context_iteration(NULL, TRUE);
    if (!timed_out) g_source_remove(t);
    if (how < 2) {
        gchar* text = NULL;
        g_file_get_contents(logpath, &text, NULL, NULL);
        g_string_append_printf(w.log, "--- bridge: %s", text ? text : "(no log)\n");
        g_free(text);
    }
    g_remove(logpath);
    g_clear_object(&cancel);
    g_strfreev(env);
    g_rand_free(rnd);
    g_free(seed_s);
    g_free(logpath);
    return g_string_free(w.log, FALSE);
}

static gchar* spec_json(gboolean rust, GRand* rnd_c) {
    static const gchar* const S[] = {"python3", "", "caf\xc3\xa9 \"q\" \\ \x01\x1f\t\r\n\x7f", NULL};
    IpynbKernelSpec spec = {(gchar*)S[g_rand_int_range(rnd_c, 0, 4)], (gchar*)S[g_rand_int_range(rnd_c, 0, 4)],
                            (gchar*)S[g_rand_int_range(rnd_c, 0, 4)]};
    gchar* json = rust ? ipynb_kernel_spec_to_json(&spec) : c_ipynb_kernel_spec_to_json(&spec);
    gchar* info = rust ? ipynb_kernel_spec_language_info(&spec) : c_ipynb_kernel_spec_language_info(&spec);
    gchar* s = g_strdup_printf("%s | %s", json, show(info));
    g_free(json);
    g_free(info);
    return s;
}

static gchar* start_missing(gboolean rust) {
    IpynbKernel* k = rust ? ipynb_kernel_new(NULL, NULL) : c_ipynb_kernel_new(NULL, NULL);
    const gchar* argv[] = {"no-such-bridge-xyz", NULL};
    GError* error = NULL;
    gboolean ok = rust ? ipynb_kernel_start(k, argv, NULL, NULL, NULL, &error) : c_ipynb_kernel_start(k, argv, NULL, NULL, NULL, &error);
    gint state = rust ? ipynb_kernel_get_state(k) : c_ipynb_kernel_get_state(k);
    if (rust) {
        ipynb_kernel_execute(k, 1, "x");
        ipynb_kernel_free(k);
    } else {
        c_ipynb_kernel_execute(k, 1, "x");
        c_ipynb_kernel_free(k);
    }
    gchar* s = g_strdup_printf("%d %d %s %d %s", ok, state, error ? g_quark_to_string(error->domain) : "-", error ? error->code : -1,
                               error ? error->message : "-");
    g_clear_error(&error);
    return s;
}

int main(int argc, char** argv) {
    if (argc < 4) {
        fprintf(stderr, "usage: %s <rounds> <seed> <work dir>\n", argv[0]);
        return 2;
    }
    signal(SIGPIPE, SIG_IGN);
    gint rounds = atoi(argv[1]);
    guint32 seed = (guint32)atoi(argv[2]);
    const gchar* work = argv[3];
    g_mkdir_with_parents(work, 0755);
    gchar* dir = g_path_get_dirname(__FILE__);
    script = g_build_filename(dir, "fake_ipynb_bridge.py", NULL);
    g_free(dir);

    same("start missing", NULL, start_missing(FALSE), start_missing(TRUE));
    c_ipynb_kernel_free(NULL);
    ipynb_kernel_free(NULL);
    c_ipynb_kernel_spec_free(NULL);
    ipynb_kernel_spec_free(NULL);
    GRand* rc = g_rand_new_with_seed(seed);
    GRand* rr = g_rand_new_with_seed(seed);
    for (gint i = 0; i < 200; i++) same("spec json", NULL, spec_json(FALSE, rc), spec_json(TRUE, rr));
    g_rand_free(rc);
    g_rand_free(rr);

    for (gint round = 0; round < rounds; round++) {
        guint32 s = seed * 100003u + (guint32)round;
        gchar* ctx = g_strdup_printf("round %d", round);
        gchar* log_c = run_session(FALSE, s, work, round);
        gchar* log_r = run_session(TRUE, s, work, round);
        if (strstr(log_c, "TIMEOUT") || strstr(log_r, "TIMEOUT")) timeouts++;
        if (g_getenv("IPYNB_DIFF_SHOW")) printf("round %d\n%s\n", round, log_c);
        same("session", ctx, log_c, log_r);
        /* 1: no such program; 2: cancelled; 3: both */
        gint how = round % 10 == 3 ? 1 : round % 10 == 7 ? 2 : round % 10 == 5 ? 3 : 0;
        log_c = run_list(FALSE, s, work, round, how);
        log_r = run_list(TRUE, s, work, round, how);
        if (g_getenv("IPYNB_DIFF_SHOW")) printf("list %d\n%s\n", round, log_c);
        same("list", ctx, log_c, log_r);
        g_free(ctx);
    }
    printf("%d rounds, %ld callbacks, %ld bridges exited, %ld timeouts, %ld comparisons, %d differences\n", rounds, callbacks,
           exits, timeouts, compared, failures + (gint)timeouts);
    return failures != 0 || timeouts != 0;
}
