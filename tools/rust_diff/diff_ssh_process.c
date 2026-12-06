/* Differential test of ssh_process (tools/rust_difftest.sh src/core/ssh_process.c):
 * the old C (c_ssh_process_*) and the Rust (ssh_process_*), one after the
 * other in each round with the same random choices, from a worker thread.
 * A round wraps either a subprocess (sh -c with a script: output and exit
 * statuses, stdin echoed, a big output, a kill by a signal, a hang, standard
 * error written) or an exec channel of a link up to the libssh test server
 * (hello with its stderr, exit42, echo, flood, hang, echo-cmd:), then runs
 * one of the uses: stdin written or not and closed, stdout read, waited
 * for, stopped before or after reading, freed while still running. The
 * streams returned, what was read, the statuses and, for a subprocess, how
 * it ended (a ref kept by the test) must be the same.
 *
 * usage: run <rounds> <seed> */
#include "core/ssh_channel.h"
#include "core/ssh_link.h"
#include "core/ssh_process.h"

#include "../../tests/ssh_test_server.h"

#include <string.h>

SshProcess* c_ssh_process_new_subprocess(GSubprocess* p);
SshProcess* c_ssh_process_new_channel(GIOStream* channel);
GOutputStream* c_ssh_process_get_stdin(SshProcess* p);
GInputStream* c_ssh_process_get_stdout(SshProcess* p);
void c_ssh_process_force_exit(SshProcess* p);
gint c_ssh_process_wait(SshProcess* p);
void c_ssh_process_free(SshProcess* p);

typedef struct {
    SshProcess* (*new_sub)(GSubprocess*);
    SshProcess* (*new_ch)(GIOStream*);
    GOutputStream* (*in)(SshProcess*);
    GInputStream* (*out)(SshProcess*);
    void (*force)(SshProcess*);
    gint (*wait)(SshProcess*);
    void (*free)(SshProcess*);
} Api;

static const Api apis[2] = {
    { c_ssh_process_new_subprocess, c_ssh_process_new_channel, c_ssh_process_get_stdin, c_ssh_process_get_stdout,
      c_ssh_process_force_exit, c_ssh_process_wait, c_ssh_process_free },
    { ssh_process_new_subprocess, ssh_process_new_channel, ssh_process_get_stdin, ssh_process_get_stdout,
      ssh_process_force_exit, ssh_process_wait, ssh_process_free },
};

static const gchar* scripts[] = {
    "echo hi",
    "echo out; echo err >&2; exit 3",
    "cat",
    "cat; exit 7",
    "head -c 300000 /dev/zero | tr '\\0' z",
    "kill -9 $$",
    "exec sleep 5",
    "printf 'a\\nb'; exit 255",
    "cat >/dev/null; echo done",
};

static const gchar* commands[] = { "hello", "exit42", "echo", "flood", "hang", "echo-cmd:abc def" };

typedef struct {
    gboolean channel;
    guint which; /* script or command */
    guint use;   /* see run() */
    gsize in_len;
    gsize read_max; /* after a stop */
    gsize chunk;
} Choice;

static SshLink* link_up;

/* Whether a script or command ends by itself once its stdin is closed */
static gboolean ends(const Choice* c) {
    return c->channel ? strcmp(commands[c->which], "hang") != 0 : c->which != 6;
}

/* Reads up to max bytes in chunks of up to chunk (to the end when max is 0) */
static void read_some(GInputStream* in, gsize max, gsize chunk, GString* res) {
    GByteArray* all = g_byte_array_new();
    gchar* buf = g_malloc(chunk + 1);
    gssize n = 0;
    GError* e = NULL;
    while ((max == 0 || all->len < max) && (n = g_input_stream_read(in, buf, max == 0 ? chunk : MIN(chunk, max - all->len), NULL, &e)) > 0)
        g_byte_array_append(all, (const guint8*)buf, (guint)n);
    gchar* sum = g_compute_checksum_for_data(G_CHECKSUM_SHA1, all->data, all->len);
    g_string_append_printf(res, " read=%zd,%u,%.12s", n < 0 ? -1 : n > 0 ? 1 : 0, all->len, sum);
    if (all->len > 0 && all->len < 40) g_string_append_len(res, (const gchar*)all->data, (gssize)all->len);
    g_free(sum);
    g_clear_error(&e);
    g_free(buf);
    g_byte_array_unref(all);
}

static void write_some(GOutputStream* out, gsize n, GString* res) {
    gchar* data = g_malloc(n + 1);
    for (gsize i = 0; i < n; i++) data[i] = (gchar)('a' + i % 26);
    gsize done = 0;
    gboolean ok = g_output_stream_write_all(out, data, n, &done, NULL, NULL);
    g_string_append_printf(res, " wrote=%d,%zu", ok, done);
    g_free(data);
}

typedef struct {
    int side;
    const Choice* c;
    GString* res;
} Job;

static gpointer run(gpointer data) {
    Job* j = data;
    const Api* a = &apis[j->side];
    const Choice* c = j->c;
    GString* res = j->res;
    GSubprocess* sp = NULL;
    SshProcess* p;
    if (c->channel) {
        GError* e = NULL;
        SshChannel* ch = ssh_link_open_channel_sync(link_up, SSH_CHANNEL_KIND_EXEC, commands[c->which], 0, 0, NULL, &e);
        if (ch == NULL) {
            g_string_append_printf(res, "open failed %s", e != NULL ? e->message : "?");
            g_clear_error(&e);
            return NULL;
        }
        p = a->new_ch(G_IO_STREAM(ch));
        g_string_append_printf(res, "ch in=%d out=%d", a->in(p) == g_io_stream_get_output_stream(G_IO_STREAM(ch)),
                               a->out(p) == g_io_stream_get_input_stream(G_IO_STREAM(ch)));
        g_object_unref(ch);
    } else {
        const gchar* argv[] = { "sh", "-c", scripts[c->which], NULL };
        sp = g_subprocess_newv(argv,
                               G_SUBPROCESS_FLAGS_STDIN_PIPE | G_SUBPROCESS_FLAGS_STDOUT_PIPE |
                                   G_SUBPROCESS_FLAGS_STDERR_SILENCE,
                               NULL);
        p = a->new_sub(sp);
        g_string_append_printf(res, "sp in=%d out=%d", a->in(p) == g_subprocess_get_stdin_pipe(sp),
                               a->out(p) == g_subprocess_get_stdout_pipe(sp));
    }
    gboolean echoes = c->channel ? strcmp(commands[c->which], "echo") == 0 : (c->which == 2 || c->which == 3);
    guint use = c->use;
    if (!ends(c) && use < 3) use = 3 + use % 3; /* a hang is stopped first */
    switch (use) {
    case 0: /* close stdin, read, wait */
    case 1: /* write, close, read, wait */
        /* An echo would block on its output past the pipe or window */
        if (use == 1) write_some(a->in(p), echoes ? MIN(c->in_len, 40000) : MIN(c->in_len, 1000), res);
        g_output_stream_close(a->in(p), NULL, NULL);
        read_some(a->out(p), 0, c->chunk, res);
        g_string_append_printf(res, " status=%d", a->wait(p));
        break;
    case 2: /* wait only (stdin closed: cat ends) */
        g_output_stream_close(a->in(p), NULL, NULL);
        if (!echoes && (c->channel ? strcmp(commands[c->which], "flood") != 0 : c->which != 4)) {
            g_string_append_printf(res, " status=%d", a->wait(p));
        } else {
            read_some(a->out(p), 0, c->chunk, res);
            g_string_append_printf(res, " status=%d", a->wait(p));
        }
        break;
    case 3: /* stopped, then read, waited for */
        a->force(p);
        read_some(a->out(p), c->read_max, c->chunk, res);
        g_string_append_printf(res, " status=%d", a->wait(p));
        break;
    case 4: /* stopped twice, waited for twice */
        a->force(p);
        a->force(p);
        g_string_append_printf(res, " status=%d,%d", a->wait(p), a->wait(p));
        break;
    default: /* freed while running */
        break;
    }
    a->free(p);
    if (sp != NULL) {
        g_subprocess_wait(sp, NULL, NULL);
        g_string_append_printf(res, " end=%d,%d,%d", g_subprocess_get_if_exited(sp),
                               g_subprocess_get_if_exited(sp) ? g_subprocess_get_exit_status(sp) : -1,
                               g_subprocess_get_if_signaled(sp) ? g_subprocess_get_term_sig(sp) : 0);
        g_object_unref(sp);
    }
    return NULL;
}

static void on_ask(SshLinkAsk* ask, SshLinkAskKind kind, const gchar* prompt, gpointer data) {
    (void)prompt;
    (void)data;
    if (kind == SSH_LINK_ASK_NOTICE) return;
    ssh_link_reply(ask, kind == SSH_LINK_ASK_CONFIRM ? "yes" : "proc-pw");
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
    gchar* tmp = g_dir_make_tmp("diff-ssh-process-XXXXXX", NULL);
    gchar* kh = g_build_filename(tmp, "known_hosts", NULL);
    ssh_link_set_test_options("", kh, FALSE, FALSE);
    ssh_link_set_keepalive_ms(0);
    SshTestServer* server = ssh_test_server_start("tester", "proc-pw");
    SshTarget t = { .host = "127.0.0.1", .user = "tester", .port = server->port };
    gint w = 0;
    link_up = ssh_link_connect(&t, on_ask, NULL, on_ready, &w);
    while (w == 0) g_main_context_iteration(NULL, TRUE);
    if (w != 1) g_error("the link did not connect");

    /* ssh_process_free(NULL) does nothing on both sides */
    c_ssh_process_free(NULL);
    ssh_process_free(NULL);

    guint64 differences = 0;
    gboolean verbose = g_getenv("DIFF_VERBOSE") != NULL;
    for (guint round = 0; round < rounds; round++) {
        Choice c = { 0 };
        c.channel = g_rand_boolean(r);
        c.which = (guint)g_rand_int_range(r, 0, c.channel ? (gint)G_N_ELEMENTS(commands) : (gint)G_N_ELEMENTS(scripts));
        c.use = (guint)g_rand_int_range(r, 0, 6);
        c.in_len = (gsize)(g_rand_boolean(r) ? g_rand_int_range(r, 0, 100) : g_rand_int_range(r, 0, 400000));
        c.read_max = (gsize)g_rand_int_range(r, 1, 100);
        c.chunk = (gsize)(g_rand_boolean(r) ? g_rand_int_range(r, 1, 20) : g_rand_int_range(r, 20, 70000));
        GString* res[2];
        for (int side = 0; side < 2; side++) {
            res[side] = g_string_new(NULL);
            Job j = { side, &c, res[side] };
            g_thread_join(g_thread_new("side", run, &j));
        }
        if (verbose) g_print("%u: %s\n", round, res[0]->str);
        if (strcmp(res[0]->str, res[1]->str) != 0) {
            differences++;
            g_print("DIFF round %u\n  C:    %s\n  Rust: %s\n", round, res[0]->str, res[1]->str);
        }
        g_string_free(res[0], TRUE);
        g_string_free(res[1], TRUE);
    }
    ssh_link_close(link_up);
    ssh_link_unref(link_up);
    ssh_test_server_stop(server);
    const gchar* rm_argv[] = { "rm", "-rf", tmp, NULL };
    g_spawn_sync(NULL, (gchar**)rm_argv, NULL, G_SPAWN_SEARCH_PATH, NULL, NULL, NULL, NULL, NULL, NULL);
    g_print("%u rounds, %u comparisons, %" G_GUINT64_FORMAT " differences\n", rounds, rounds, differences);
    g_free(kh);
    g_free(tmp);
    g_rand_free(r);
    return differences == 0 ? 0 : 1;
}
