/* Differential test of ssh_link_exec (tools/rust_difftest.sh src/core/ssh_link_exec.c):
 * the old C (c_ssh_link_exec) and the Rust (ssh_link_exec), one after the
 * other in each round with the same random choices, on a link up to the
 * libssh test server (tests/ssh_test_server.h). A round runs a command
 * (hello with its stderr, exit42, echo with 0 to 300,000 bytes of input or
 * none, a 2 MiB flood, a hang ended by a cancellable fired after 0 to 30 ms
 * from a thread or before the call; a cancellable never fired or fired
 * before the call elsewhere, echo-cmd:, pty-cmd:, an unknown command the server
 * refuses), from the main thread (the call waits for a worker) or a worker
 * thread, stderr asked for or not, the error asked for or not. The result,
 * status, stdout and stderr (length and checksum) and the error must be
 * the same.
 *
 * usage: run <rounds> <seed> */
#include "core/ssh_link.h"
#include "core/ssh_link_exec.h"

#include "../../tests/ssh_test_server.h"

#include <string.h>

gboolean c_ssh_link_exec(SshLink* link, const gchar* command, GBytes* input, GCancellable* cancel, gint* status,
                         GBytes** out, GBytes** err, GError** error);

typedef gboolean (*ExecFunc)(SshLink*, const gchar*, GBytes*, GCancellable*, gint*, GBytes**, GBytes**, GError**);
static const ExecFunc execs[2] = { c_ssh_link_exec, ssh_link_exec };

static SshLink* link_up;

static const gchar* commands[] = { "hello", "exit42", "echo", "flood", "hang", "echo-cmd:a b\tc", "pty-cmd:x", "nope" };

typedef struct {
    guint command;
    gsize in_len; /* G_MAXSIZE: no input */
    gint cancel_ms; /* -1: no cancellable, -2: cancelled before */
    gboolean worker, want_err, want_error;
} Choice;

static void sum(GString* res, const gchar* name, GBytes* b) {
    if (b == NULL) {
        g_string_append_printf(res, " %s=NULL", name);
        return;
    }
    gsize len;
    const guchar* d = g_bytes_get_data(b, &len);
    gchar* s = g_compute_checksum_for_data(G_CHECKSUM_SHA1, d != NULL ? d : (const guchar*)"", len);
    g_string_append_printf(res, " %s=%zu,%.10s", name, len, s);
    g_free(s);
}

typedef struct {
    GCancellable* cancel;
    gint ms;
} Fire;

/* Cancels after a delay, from a thread of its own (the call blocks the
 * caller's thread) */
static gpointer fire(gpointer data) {
    Fire* f = data;
    g_usleep((gulong)f->ms * 1000);
    g_cancellable_cancel(f->cancel);
    return NULL;
}

typedef struct {
    int side;
    const Choice* c;
    GString* res;
} Job;

static gpointer run(gpointer data) {
    Job* j = data;
    const Choice* c = j->c;
    GBytes* input = NULL;
    if (c->in_len != G_MAXSIZE) {
        guchar* buf = g_malloc(c->in_len + 1);
        for (gsize i = 0; i < c->in_len; i++) buf[i] = (guchar)(i * 7 + 3);
        input = g_bytes_new_take(buf, c->in_len);
    }
    GCancellable* cancel = c->cancel_ms == -1 ? NULL : g_cancellable_new();
    GThread* timer = NULL;
    Fire f = { cancel, c->cancel_ms };
    if (c->cancel_ms == -2) g_cancellable_cancel(cancel);
    else if (c->cancel_ms >= 0) timer = g_thread_new("fire", fire, &f);
    gint status = 12345;
    GBytes* out = (GBytes*)0x1;
    GBytes* err = (GBytes*)0x1;
    GError* e = NULL;
    gboolean ok = execs[j->side](link_up, commands[c->command], input, cancel, &status, &out, c->want_err ? &err : NULL,
                                 c->want_error ? &e : NULL);
    g_string_append_printf(j->res, "ok=%d status=%d", ok, ok ? status : 0);
    sum(j->res, "out", out);
    if (c->want_err) sum(j->res, "err", err);
    if (e != NULL)
        g_string_append_printf(j->res, " error=%s,%d,%s", g_quark_to_string(e->domain), e->code, e->message);
    g_clear_error(&e);
    if (out != NULL) g_bytes_unref(out);
    if (c->want_err && err != NULL) g_bytes_unref(err);
    if (timer != NULL) g_thread_join(timer);
    if (cancel != NULL) g_object_unref(cancel);
    if (input != NULL) g_bytes_unref(input);
    return NULL;
}

static void on_ask(SshLinkAsk* ask, SshLinkAskKind kind, const gchar* prompt, gpointer data) {
    (void)prompt;
    (void)data;
    if (kind == SSH_LINK_ASK_NOTICE) return;
    ssh_link_reply(ask, kind == SSH_LINK_ASK_CONFIRM ? "yes" : "exec-pw");
}

static void on_ready(SshLink* link, gboolean ok, const gchar* error_text, gpointer data) {
    (void)link;
    (void)error_text;
    gint* w = data;
    *w = ok ? 1 : 2;
}

int main(int argc, char** argv) {
    if (argc < 3) {
        g_printerr("usage: run <rounds> <seed>\n");
        return 2;
    }
    guint rounds = (guint)atoi(argv[1]);
    GRand* r = g_rand_new_with_seed((guint32)atoi(argv[2]));
    gchar* tmp = g_dir_make_tmp("diff-ssh-link-exec-XXXXXX", NULL);
    gchar* kh = g_build_filename(tmp, "known_hosts", NULL);
    ssh_link_set_test_options("", kh, FALSE, FALSE);
    ssh_link_set_keepalive_ms(0);
    SshTestServer* server = ssh_test_server_start("tester", "exec-pw");
    SshTarget t = { .host = "127.0.0.1", .user = "tester", .port = server->port };
    gint w = 0;
    link_up = ssh_link_connect(&t, on_ask, NULL, on_ready, &w);
    while (w == 0) g_main_context_iteration(NULL, TRUE);
    if (w != 1) g_error("the link did not connect");

    guint differences = 0;
    gboolean verbose = g_getenv("DIFF_VERBOSE") != NULL;
    for (guint round = 0; round < rounds; round++) {
        Choice c = { 0 };
        c.command = (guint)g_rand_int_range(r, 0, G_N_ELEMENTS(commands));
        gint k = g_rand_int_range(r, 0, 4);
        c.in_len = k == 0 ? G_MAXSIZE : k == 1 ? 0 : k == 2 ? (gsize)g_rand_int_range(r, 1, 200) : (gsize)g_rand_int_range(r, 200, 300000);
        /* A delayed cancel only for hang: elsewhere its outcome would
         * depend on the timing; -3: a cancellable never fired */
        gint m = g_rand_int_range(r, 0, 4);
        c.cancel_ms = m == 0 ? -1 : m == 1 ? -2 : -3;
        if (strcmp(commands[c.command], "hang") == 0 && c.cancel_ms != -2) c.cancel_ms = g_rand_int_range(r, 0, 31);
        c.worker = g_rand_boolean(r);
        c.want_err = g_rand_boolean(r);
        c.want_error = g_rand_int_range(r, 0, 5) > 0;
        GString* res[2];
        for (int side = 0; side < 2; side++) {
            res[side] = g_string_new(NULL);
            Job j = { side, &c, res[side] };
            if (c.worker) g_thread_join(g_thread_new("side", run, &j));
            else run(&j); /* the call waits for a worker of its own */
        }
        if (verbose) g_print("%u: %s %s\n", round, commands[c.command], res[0]->str);
        if (strcmp(res[0]->str, res[1]->str) != 0) {
            differences++;
            g_print("DIFF round %u (%s, in %zd, cancel %d, worker %d)\n  C:    %s\n  Rust: %s\n", round,
                    commands[c.command], c.in_len == G_MAXSIZE ? (gssize)-1 : (gssize)c.in_len, c.cancel_ms, c.worker,
                    res[0]->str, res[1]->str);
        }
        g_string_free(res[0], TRUE);
        g_string_free(res[1], TRUE);
    }
    ssh_link_close(link_up);
    ssh_link_unref(link_up);
    ssh_test_server_stop(server);
    const gchar* rm_argv[] = { "rm", "-rf", tmp, NULL };
    g_spawn_sync(NULL, (gchar**)rm_argv, NULL, G_SPAWN_SEARCH_PATH, NULL, NULL, NULL, NULL, NULL, NULL);
    g_print("%u rounds, %u comparisons, %u differences\n", rounds, rounds, differences);
    g_free(kh);
    g_free(tmp);
    g_rand_free(r);
    return differences == 0 ? 0 : 1;
}
